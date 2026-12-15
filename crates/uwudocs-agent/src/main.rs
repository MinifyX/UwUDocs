//! The intake agent. Watches a folder (NAS share, scanner target) and sends every new file to the
//! server, sealed to the owner's intake key: the server can read it only once the owner is logged
//! in. The agent never holds the password, only an upload token from `pair`.
//!
//!   uwudocs-agent pair <config.json> <server url> <account>   (password in UWUDOCS_PASSWORD or on stdin)
//!   uwudocs-agent watch <config.json> <folder>
//!
//! Sent files move to `<folder>/fertig/`, files the server refuses to `<folder>/fehler/`.

use std::collections::HashMap;
use std::io::BufRead as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use uwudocs_core::wire::IntakeHead;
use uwudocs_core::{Client, Error};

const POLL: Duration = Duration::from_secs(10);
/// Size and change time: a file with the same stamp is the same file.
type Stamp = (u64, SystemTime);
/// The server takes up to 100 MiB, sealing adds a little.
const MAX_FILE: u64 = 100 * 1024 * 1024 - 64 * 1024;
const DONE: &str = "fertig";
const FAILED: &str = "fehler";

#[derive(Serialize, Deserialize)]
struct Config {
    url: String,
    /// The server's transport key (hex), pinned at pairing.
    pin: String,
    token: String,
    /// The owner's intake key (hex).
    intake_key: String,
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["pair", config, url, name] => pair(Path::new(config), url, name),
        ["watch", config, folder] => watch(Path::new(config), Path::new(folder)),
        _ => bail!("Aufruf: uwudocs-agent pair <config.json> <server-url> <konto> | watch <config.json> <ordner>"),
    }
}

fn pair(config: &Path, url: &str, name: &str) -> anyhow::Result<()> {
    let password = match std::env::var("UWUDOCS_PASSWORD") {
        Ok(p) => p,
        Err(_) => {
            eprint!("Passwort für {name}: ");
            read_password()?
        }
    };
    let client = Client::connect(url, std::env::var("UWUDOCS_PIN").ok().as_deref())?;
    client.login(name, &password)?;
    let (token, intake_key) = client.pair_agent()?;
    let _ = client.logout();
    let cfg =
        Config { url: client.base_url().to_owned(), pin: client.server_key(), token: token.to_string(), intake_key };
    write_private(config, &serde_json::to_vec_pretty(&cfg)?)?;
    println!("Gekoppelt. Server-Schlüssel {} (mit dem Wert in der App vergleichen).", cfg.pin);
    Ok(())
}

/// Reads a line from stdin, without echo when it is a terminal.
fn read_password() -> std::io::Result<String> {
    #[cfg(unix)]
    let saved = {
        use std::os::fd::AsRawFd as _;
        let fd = std::io::stdin().as_raw_fd();
        let mut term = std::mem::MaybeUninit::<libc::termios>::uninit();
        // SAFETY: tcgetattr fills `term` when it returns 0; only then is it read.
        (unsafe { libc::tcgetattr(fd, term.as_mut_ptr()) } == 0).then(|| {
            let saved = unsafe { term.assume_init() };
            let mut quiet = saved;
            quiet.c_lflag &= !libc::ECHO;
            // SAFETY: a valid termios for the same terminal.
            unsafe { libc::tcsetattr(fd, libc::TCSANOW, &quiet) };
            (fd, saved)
        })
    };
    let mut line = String::new();
    let read = std::io::stdin().lock().read_line(&mut line);
    #[cfg(unix)]
    if let Some((fd, saved)) = saved {
        // SAFETY: restores the settings read above.
        unsafe { libc::tcsetattr(fd, libc::TCSANOW, &saved) };
        eprintln!();
    }
    read?;
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

/// Writes the config readable only by the agent's user: the token lets anyone fill the inbox.
fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut file = opts.open(path)?;
    // The mode above only applies to a new file; an existing one may be readable for others.
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    std::io::Write::write_all(&mut file, bytes)?;
    Ok(())
}

fn watch(config: &Path, folder: &Path) -> anyhow::Result<()> {
    let cfg: Config =
        serde_json::from_slice(&std::fs::read(config).context("Konfiguration fehlt, erst pair ausführen")?)?;
    for sub in [DONE, FAILED] {
        std::fs::create_dir_all(folder.join(sub))?;
    }
    println!("Beobachte {}", folder.display());
    let mut seen = HashMap::new();
    // Sent, but the move to fertig/ failed: never sent again while the file stays the same.
    let mut sent = HashMap::new();
    // Failures in a row and when to try again, so a file that keeps failing does not hog the line.
    let mut backoff: HashMap<PathBuf, (u32, Instant)> = HashMap::new();
    loop {
        let mut ready = ready_files(folder, &mut seen).unwrap_or_else(|e| {
            eprintln!("Ordner nicht lesbar: {e}");
            Vec::new()
        });
        ready.retain(|p| backoff.get(p).is_none_or(|(_, at)| Instant::now() >= *at));
        if !ready.is_empty() {
            match Client::connect(&cfg.url, Some(&cfg.pin)) {
                Ok(client) => {
                    for path in ready {
                        match send(&client, &cfg, folder, &path, &mut sent) {
                            Ok(()) => drop(backoff.remove(&path)),
                            Err(e) => {
                                eprintln!("{}: {e:#}", path.display());
                                let fails = backoff.get(&path).map_or(0, |b| b.0) + 1;
                                backoff.insert(path, (fails, Instant::now() + retry_delay(fails)));
                            }
                        }
                    }
                }
                Err(Error::KeyChanged) => bail!("{}", Error::KeyChanged),
                Err(e) => eprintln!("{e}"),
            }
        }
        sent.retain(|p: &PathBuf, _| p.exists());
        backoff.retain(|p, _| p.exists());
        std::thread::sleep(POLL);
    }
}

/// Doubles with every failure, up to about 40 minutes.
fn retry_delay(fails: u32) -> Duration {
    POLL * 2u32.pow(fails.min(8))
}

/// Files that kept size and change time since the previous look, so a scanner is done writing.
/// Skips folders, hidden files and partial downloads.
fn ready_files(folder: &Path, seen: &mut HashMap<PathBuf, Stamp>) -> std::io::Result<Vec<PathBuf>> {
    let mut now = HashMap::new();
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let meta = entry.metadata()?;
        if !meta.is_file()
            || name.starts_with('.')
            || [".tmp", ".part", ".crdownload"].iter().any(|s| name.ends_with(s))
        {
            continue;
        }
        now.insert(entry.path(), (meta.len(), meta.modified()?));
    }
    let mut ready: Vec<PathBuf> = now.iter().filter(|(p, v)| seen.get(*p) == Some(v)).map(|(p, _)| p.clone()).collect();
    ready.sort();
    for p in &ready {
        now.remove(p);
    }
    *seen = now;
    Ok(ready)
}

fn send(
    client: &Client,
    cfg: &Config,
    folder: &Path,
    path: &Path,
    sent: &mut HashMap<PathBuf, Stamp>,
) -> anyhow::Result<()> {
    let filename = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let meta = std::fs::metadata(path)?;
    let stamp = (meta.len(), meta.modified()?);
    if sent.get(path) == Some(&stamp) {
        return move_into(folder, DONE, path)
            .with_context(|| format!("schon gesendet, nicht nach {DONE}/ verschiebbar"));
    }
    if meta.len() > MAX_FILE || filename.len() > 255 {
        move_into(folder, FAILED, path)?;
        bail!("zu groß oder Name zu lang, nach {FAILED}/ verschoben");
    }
    let bytes = std::fs::read(path)?;
    let created_at =
        stamp.1.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    let head = IntakeHead { content_type: content_type(&filename).to_owned(), filename, created_at, source: None };
    match client.send_to_inbox(&cfg.token, &cfg.intake_key, &head, &bytes) {
        Ok(()) => {
            sent.insert(path.to_owned(), stamp);
            move_into(folder, DONE, path).with_context(|| format!("gesendet, aber nicht nach {DONE}/ verschiebbar"))?;
            sent.remove(path);
            println!("{} gesendet", head.filename);
            Ok(())
        }
        // Refused for good (wrong token, bad request): out of the way, the rest goes on.
        Err(e) if refused_for_good(&e) => {
            move_into(folder, FAILED, path)?;
            bail!("{e}, nach {FAILED}/ verschoben")
        }
        Err(e @ Error::Server { status: 400, .. }) if e.to_string().contains("too old") => {
            bail!("{e} (Uhrzeit dieses Geräts prüfen)")
        }
        // Network, busy, inbox full, a proxy in the way: the file stays and is tried again.
        Err(e) => Err(e.into()),
    }
}

/// Only the server's own sealed refusals count, never a proxy's; a stale or replayed request
/// (wrong clock, server just restarted) and a full inbox can work later.
fn refused_for_good(e: &Error) -> bool {
    match e {
        Error::Unauthorized => true,
        Error::Server { status: 409 | 429, .. } | Error::Server { sealed: false, .. } => false,
        Error::Server { status: 400, message, .. } => !["too old", "replayed"].iter().any(|m| message.contains(m)),
        Error::Server { status, .. } => (400..500).contains(status),
        _ => false,
    }
}

/// Moves the file into a subfolder, never over an existing one.
fn move_into(folder: &Path, sub: &str, path: &Path) -> std::io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut target = folder.join(sub).join(&name);
    let mut n = 1;
    while target.exists() {
        target = folder.join(sub).join(format!("{n}-{name}"));
        n += 1;
    }
    std::fs::rename(path, target)
}

/// The usual document, picture and office types; anything else goes as a plain file.
fn content_type(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "heic" | "heif" => "image/heic",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "md" => "text/markdown",
        "rtf" => "application/rtf",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "odp" => "application/vnd.oasis.opendocument.presentation",
        "pages" => "application/vnd.apple.pages",
        "numbers" => "application/vnd.apple.numbers",
        "key" => "application/vnd.apple.keynote",
        "eml" => "message/rfc822",
        "msg" => "application/vnd.ms-outlook",
        "xml" => "application/xml",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_until_files_stop_changing_and_moves_without_overwriting() {
        let dir = std::env::temp_dir().join(format!("uwudocs-agent-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(DONE)).unwrap();
        std::fs::write(dir.join("scan.pdf"), b"%PDF-1").unwrap();
        std::fs::write(dir.join(".hidden"), b"x").unwrap();
        std::fs::write(dir.join("halb.pdf.part"), b"x").unwrap();
        let mut seen = HashMap::new();
        assert!(ready_files(&dir, &mut seen).unwrap().is_empty(), "first look: maybe still being written");
        let ready = ready_files(&dir, &mut seen).unwrap();
        assert_eq!(ready, vec![dir.join("scan.pdf")]);

        std::fs::write(dir.join(DONE).join("scan.pdf"), b"older").unwrap();
        move_into(&dir, DONE, &ready[0]).unwrap();
        assert_eq!(std::fs::read(dir.join(DONE).join("1-scan.pdf")).unwrap(), b"%PDF-1");
        assert!(ready_files(&dir, &mut seen).unwrap().is_empty());
        assert_eq!(content_type("Brief.PDF"), "application/pdf");
        assert_eq!(content_type("Tabelle.xlsx"), "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_sealed_refusals_move_the_file_to_fehler() {
        let server = |status, message: &str, sealed| Error::Server { status, message: message.into(), sealed };
        assert!(refused_for_good(&Error::Unauthorized));
        assert!(refused_for_good(&server(400, "bad request", true)));
        assert!(refused_for_good(&server(413, "too large", true)));
        assert!(!refused_for_good(&server(400, "request too old or clock wrong", true)));
        assert!(!refused_for_good(&server(400, "replayed request", true)));
        assert!(!refused_for_good(&server(409, "inbox full", true)));
        assert!(!refused_for_good(&server(413, "keine UwUDocs-Antwort", false)));
        assert!(!refused_for_good(&Error::Network("x".into())));
        assert_eq!(retry_delay(1), POLL * 2);
        assert_eq!(retry_delay(50), retry_delay(8));
    }

    #[cfg(unix)]
    #[test]
    fn config_becomes_private_even_when_it_existed() {
        use std::os::unix::fs::PermissionsExt as _;
        let path = std::env::temp_dir().join(format!("uwudocs-agent-cfg-{}", std::process::id()));
        std::fs::write(&path, b"{}").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&path, b"{\"x\":1}").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_file(path).unwrap();
    }
}

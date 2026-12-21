//! The intake agent. Watches a folder (NAS share, scanner target) and sends every new file to the
//! server, sealed to the owner's intake key: the server can read it only once the owner is logged
//! in. The agent never holds the password, only an upload token from `pair`.
//!
//!   uwudocs-agent pair <config.json> <server url> <account>   (password in UWUDOCS_PASSWORD or on stdin)
//!   uwudocs-agent watch <config.json> <folder>
//!
//! Sent files move to `<folder>/fertig/`, files the server refuses to `<folder>/fehler/`.
//!
//! Never sends a file that is still being written: it must rest, and a PDF, picture or Office file
//! must have its end. Empty files are never sent. A file that still grows after it was sent comes
//! back from `fertig/` and is sent again.

use std::collections::{HashMap, HashSet};
use std::io::BufRead as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use uwudocs_core::wire::IntakeHead;
use uwudocs_core::{Client, Error, whole};

const POLL: Duration = Duration::from_secs(10);
/// How long a file must rest before it is looked at (longer than a pause of a scanner between pages
/// is not needed: the end of the file is checked too).
const QUIET: Duration = Duration::from_secs(30);
/// The same for types whose end cannot be checked.
const QUIET_UNSURE: Duration = Duration::from_secs(5 * 60);
/// A file without its end that rests this long is broken, not unfinished: sent as it is.
const GIVE_UP: Duration = Duration::from_secs(60 * 60);
/// How long a sent file is watched for late writes.
const WATCH_SENT: Duration = Duration::from_secs(24 * 60 * 60);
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
    // Files in fertig/ with the stamp they were sent with.
    let mut moved: HashMap<PathBuf, (Stamp, Instant)> = HashMap::new();
    // Unfinished files already mentioned in the log.
    let mut waiting: HashSet<PathBuf> = HashSet::new();
    loop {
        bring_back(folder, &mut moved);
        let mut ready = ready_files(folder, &mut seen).unwrap_or_else(|e| {
            eprintln!("Ordner nicht lesbar: {e}");
            Vec::new()
        });
        ready.retain(|(p, ..)| backoff.get(p).is_none_or(|(_, at)| Instant::now() >= *at));
        // Unfinished ones stay out before a connection is made.
        let ready: Vec<_> = ready
            .into_iter()
            .filter_map(|(path, stamp, rest)| match read_finished(&path, stamp, rest) {
                Ok(Some(bytes)) => {
                    waiting.remove(&path);
                    Some((path, stamp, bytes))
                }
                Ok(None) => {
                    if waiting.insert(path.clone()) {
                        println!("{}: noch leer oder nicht fertig geschrieben, warte", path.display());
                    }
                    None
                }
                Err(e) => {
                    eprintln!("{}: {e}", path.display());
                    None
                }
            })
            .collect();
        if !ready.is_empty() {
            match Client::connect(&cfg.url, Some(&cfg.pin)) {
                Ok(client) => {
                    for (path, stamp, bytes) in ready {
                        match send(&client, &cfg, folder, &path, stamp, &bytes, &mut sent) {
                            Ok(target) => {
                                moved.insert(target, (stamp, Instant::now()));
                                backoff.remove(&path);
                            }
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
        waiting.retain(|p| p.exists());
        std::thread::sleep(POLL);
    }
}

/// Doubles with every failure, up to about 40 minutes.
fn retry_delay(fails: u32) -> Duration {
    POLL * 2u32.pow(fails.min(8))
}

/// Files that kept size and change time for `QUIET`, with how long. Skips folders, hidden files and
/// partial downloads.
fn ready_files(
    folder: &Path,
    seen: &mut HashMap<PathBuf, (Stamp, Instant)>,
) -> std::io::Result<Vec<(PathBuf, Stamp, Duration)>> {
    let mut now = HashMap::new();
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // Gone since the listing: the others go on.
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file()
            || name.starts_with('.')
            || [".tmp", ".part", ".crdownload"].iter().any(|s| name.ends_with(s))
        {
            continue;
        }
        let stamp = (meta.len(), meta.modified()?);
        let since = seen.get(&entry.path()).filter(|(s, _)| *s == stamp).map_or_else(Instant::now, |(_, t)| *t);
        now.insert(entry.path(), (stamp, since));
    }
    *seen = now;
    let mut ready: Vec<_> = seen
        .iter()
        .map(|(p, (stamp, since))| (p.clone(), *stamp, since.elapsed()))
        .filter(|(.., rest)| *rest >= QUIET)
        .collect();
    ready.sort();
    Ok(ready)
}

/// The file's bytes, or `None` while it is empty or still being written.
fn read_finished(path: &Path, stamp: Stamp, rest: Duration) -> std::io::Result<Option<Vec<u8>>> {
    if stamp.0 == 0 {
        return Ok(None);
    }
    if stamp.0 > MAX_FILE {
        // Refused by its size alone in `send`.
        return Ok((rest >= QUIET_UNSURE).then(Vec::new));
    }
    // Opening asks a network share for the current state; the listing may be a minute old.
    let mut file = std::fs::File::open(path)?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut file, &mut bytes)?;
    let meta = file.metadata()?;
    if (meta.len(), meta.modified()?) != stamp || bytes.len() as u64 != stamp.0 {
        return Ok(None);
    }
    let finished = match whole(&bytes) {
        Some(true) => true,
        Some(false) => rest >= GIVE_UP && bytes.iter().any(|&b| b != 0),
        None => rest >= QUIET_UNSURE,
    };
    Ok(finished.then_some(bytes))
}

/// Sent files that were written to afterwards go back into the folder and are sent again.
fn bring_back(folder: &Path, moved: &mut HashMap<PathBuf, (Stamp, Instant)>) {
    moved.retain(|path, (stamp, at)| {
        let Ok(now) = std::fs::metadata(path).and_then(|m| Ok((m.len(), m.modified()?))) else { return false };
        if now == *stamp {
            return at.elapsed() < WATCH_SENT;
        }
        match move_into(folder, "", path) {
            Ok(_) => {
                println!("{} wurde nach dem Senden noch geändert, kommt noch einmal", path.display());
                false
            }
            Err(e) => {
                eprintln!("{}: {e}", path.display());
                true
            }
        }
    });
}

/// Sends the file and moves it to `fertig/`; returns where it is now.
fn send(
    client: &Client,
    cfg: &Config,
    folder: &Path,
    path: &Path,
    stamp: Stamp,
    bytes: &[u8],
    sent: &mut HashMap<PathBuf, Stamp>,
) -> anyhow::Result<PathBuf> {
    let filename = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if sent.get(path) == Some(&stamp) {
        return move_into(folder, DONE, path)
            .with_context(|| format!("schon gesendet, nicht nach {DONE}/ verschiebbar"));
    }
    if stamp.0 > MAX_FILE || filename.len() > 255 {
        move_into(folder, FAILED, path)?;
        bail!("zu groß oder Name zu lang, nach {FAILED}/ verschoben");
    }
    let created_at =
        stamp.1.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    let head = IntakeHead { content_type: content_type(&filename).to_owned(), filename, created_at, source: None };
    match client.send_to_inbox(&cfg.token, &cfg.intake_key, &head, bytes) {
        Ok(()) => {
            sent.insert(path.to_owned(), stamp);
            let target = move_into(folder, DONE, path)
                .with_context(|| format!("gesendet, aber nicht nach {DONE}/ verschiebbar"))?;
            sent.remove(path);
            println!("{} gesendet", head.filename);
            Ok(target)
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

/// Moves the file into a subfolder, never over an existing one; returns where it is now.
fn move_into(folder: &Path, sub: &str, path: &Path) -> std::io::Result<PathBuf> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut target = folder.join(sub).join(&name);
    let mut n = 1;
    while target.exists() {
        target = folder.join(sub).join(format!("{n}-{name}"));
        n += 1;
    }
    std::fs::rename(path, &target)?;
    Ok(target)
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

    /// As if every file had been resting for `d`.
    fn rest(seen: &mut HashMap<PathBuf, (Stamp, Instant)>, d: Duration) {
        seen.values_mut().for_each(|(_, t)| *t = t.checked_sub(d).unwrap());
    }

    const PDF: &[u8] = b"%PDF-1.4\nstream of a page endstream\nstartxref\n9\n%%EOF\n";

    #[test]
    fn a_scanner_that_writes_slowly_is_waited_for() {
        let dir = std::env::temp_dir().join(format!("uwudocs-agent-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(DONE)).unwrap();
        let scan = dir.join("scan.pdf");
        std::fs::write(&scan, b"").unwrap();
        std::fs::write(dir.join(".hidden"), b"x").unwrap();
        std::fs::write(dir.join("halb.pdf.part"), b"x").unwrap();
        let mut seen = HashMap::new();
        let mut look = |after: Duration| {
            ready_files(&dir, &mut seen).unwrap();
            rest(&mut seen, after);
            let ready = ready_files(&dir, &mut seen).unwrap();
            ready.into_iter().filter_map(|(p, s, r)| Some((p.clone(), s, read_finished(&p, s, r).unwrap()?))).next()
        };
        // Created empty first: never sent, however long it stays so.
        assert!(look(GIVE_UP * 2).is_none());
        // Half written, then a long pause between two pages.
        std::fs::write(&scan, &PDF[..30]).unwrap();
        assert!(look(QUIET_UNSURE * 2).is_none());
        // Written to its end, but only just now.
        std::fs::write(&scan, PDF).unwrap();
        assert!(look(Duration::ZERO).is_none());
        let (path, stamp, bytes) = look(QUIET).unwrap();
        assert_eq!((&path, bytes.as_slice()), (&scan, PDF));
        // Changed since it was looked at (a network share lists late): not taken.
        assert!(read_finished(&scan, (stamp.0 - 1, stamp.1), GIVE_UP).unwrap().is_none());

        // Moved, never over another file.
        std::fs::write(dir.join(DONE).join("scan.pdf"), b"older").unwrap();
        let target = move_into(&dir, DONE, &scan).unwrap();
        assert_eq!(target, dir.join(DONE).join("1-scan.pdf"));
        // Written to after that: back into the folder, to be sent again.
        let mut moved = HashMap::from([(target.clone(), (stamp, Instant::now()))]);
        bring_back(&dir, &mut moved);
        assert!(target.exists() && moved.len() == 1, "unchanged, stays");
        std::fs::write(&target, [PDF, PDF].concat()).unwrap();
        bring_back(&dir, &mut moved);
        assert!(!target.exists() && moved.is_empty());
        assert_eq!(std::fs::read(dir.join("1-scan.pdf")).unwrap(), [PDF, PDF].concat());

        // Really broken, or a type without an end: sent after a longer rest.
        let broken = |rest| read_finished(&scan, stamp_of(&scan), rest).unwrap().is_some();
        std::fs::write(&scan, &PDF[..30]).unwrap();
        assert!(!broken(GIVE_UP / 2) && broken(GIVE_UP));
        std::fs::write(&scan, b"plain text").unwrap();
        assert!(!broken(QUIET) && broken(QUIET_UNSURE));

        assert_eq!(content_type("Brief.PDF"), "application/pdf");
        assert_eq!(content_type("Tabelle.xlsx"), "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn stamp_of(p: &Path) -> Stamp {
        let m = std::fs::metadata(p).unwrap();
        (m.len(), m.modified().unwrap())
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

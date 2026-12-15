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
use std::time::{Duration, SystemTime};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use uwudocs_core::wire::IntakeHead;
use uwudocs_core::{Client, Error};

const POLL: Duration = Duration::from_secs(10);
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
            let mut line = String::new();
            std::io::stdin().lock().read_line(&mut line)?;
            line.trim_end_matches(['\r', '\n']).to_owned()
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

/// Writes the config readable only by the agent's user: the token lets anyone fill the inbox.
fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    std::io::Write::write_all(&mut opts.open(path)?, bytes)?;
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
    loop {
        let ready = ready_files(folder, &mut seen).unwrap_or_else(|e| {
            eprintln!("Ordner nicht lesbar: {e}");
            Vec::new()
        });
        if !ready.is_empty() {
            match Client::connect(&cfg.url, Some(&cfg.pin)) {
                Ok(client) => {
                    for path in ready {
                        if let Err(e) = send(&client, &cfg, folder, &path) {
                            eprintln!("{}: {e:#}", path.display());
                        }
                    }
                }
                Err(Error::KeyChanged) => bail!("{}", Error::KeyChanged),
                Err(e) => eprintln!("{e}"),
            }
        }
        std::thread::sleep(POLL);
    }
}

/// Files that kept size and change time since the previous look, so a scanner is done writing.
/// Skips folders, hidden files and partial downloads.
fn ready_files(folder: &Path, seen: &mut HashMap<PathBuf, (u64, SystemTime)>) -> std::io::Result<Vec<PathBuf>> {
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

fn send(client: &Client, cfg: &Config, folder: &Path, path: &Path) -> anyhow::Result<()> {
    let filename = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let meta = std::fs::metadata(path)?;
    if meta.len() > MAX_FILE || filename.len() > 255 {
        move_into(folder, FAILED, path)?;
        bail!("zu groß oder Name zu lang, nach {FAILED}/ verschoben");
    }
    let bytes = std::fs::read(path)?;
    let created_at =
        meta.modified()?.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    let head = IntakeHead { content_type: content_type(&filename).to_owned(), filename, created_at };
    match client.send_to_inbox(&cfg.token, &cfg.intake_key, &head, &bytes) {
        Ok(()) => {
            move_into(folder, DONE, path)?;
            println!("{} gesendet", head.filename);
            Ok(())
        }
        // Refused for good (wrong token, bad request): out of the way, the rest goes on.
        Err(e @ (Error::Unauthorized | Error::Server { status: 400..=499, .. }))
            if !matches!(e, Error::Server { status: 409 | 429, .. }) =>
        {
            move_into(folder, FAILED, path)?;
            bail!("{e}, nach {FAILED}/ verschoben")
        }
        // Network, busy, inbox full: the file stays and is tried again.
        Err(e) => Err(e.into()),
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
}

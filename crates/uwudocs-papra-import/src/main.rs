//! Moves every document of a Papra instance into UwUDocs. Reads Papra's SQLite database and its
//! storage folder directly (read only), so Papra does not need to run. Each file goes through the
//! sealed API like an upload from the app, with its Papra name and date. Running it again skips
//! what is already there (same name and date).
//!
//! Usage: uwudocs-papra-import <papra db.sqlite> <papra documents folder> <server url> <account>
//! Password in UWUDOCS_PASSWORD; UWUDOCS_PIN (hex server key) pins the server.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use rusqlite::{Connection, OpenFlags};
use uwudocs_core::Client;

/// Documents being read by the server at once; more would leave them waiting until the next login.
const IN_FLIGHT: usize = 4;
/// A little longer than the server's own limit for reading one document.
const WAIT: Duration = Duration::from_secs(330);

#[derive(Debug, PartialEq)]
struct PapraDoc {
    name: String,
    storage_key: String,
    mime_type: String,
    size: i64,
    /// Unix seconds.
    created_at: i64,
}

/// The documents not in Papra's trash, oldest first.
fn papra_documents(db: &Connection) -> anyhow::Result<Vec<PapraDoc>> {
    let encrypted: i64 = db.query_row(
        "SELECT count(*) FROM documents WHERE is_deleted = 0 AND file_encryption_key_wrapped IS NOT NULL",
        [],
        |r| r.get(0),
    )?;
    if encrypted > 0 {
        bail!("{encrypted} Dokumente sind in Papra verschlüsselt gespeichert; das kann dieser Import nicht lesen");
    }
    let mut q = db.prepare(
        "SELECT name, original_name, original_storage_key, mime_type, original_size, created_at
         FROM documents WHERE is_deleted = 0 ORDER BY created_at",
    )?;
    let rows = q.query_map([], |r| {
        let (name, original): (String, String) = (r.get(0)?, r.get(1)?);
        Ok(PapraDoc {
            // The server takes names up to 255 bytes; Papra's own name is the fallback.
            name: if name.trim().is_empty() || name.len() > 255 { original } else { name },
            storage_key: r.get(2)?,
            mime_type: r.get(3)?,
            size: r.get(4)?,
            created_at: r.get::<_, i64>(5)? / 1000,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Reads the file and refuses a storage key that leaves the folder or a file of the wrong size.
fn read_file(root: &Path, doc: &PapraDoc) -> anyhow::Result<Vec<u8>> {
    let rel = PathBuf::from(&doc.storage_key);
    if rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        bail!("ungültiger Speicherpfad {}", doc.storage_key);
    }
    let bytes = std::fs::read(root.join(rel)).with_context(|| format!("Datei {} fehlt", doc.storage_key))?;
    if i64::try_from(bytes.len()).ok() != Some(doc.size) {
        bail!("{}: {} Bytes statt {}", doc.storage_key, bytes.len(), doc.size);
    }
    Ok(bytes)
}

/// Waits until the server has read the document, so it never runs out of reading slots.
fn wait_read(client: &Client, id: &str) -> anyhow::Result<()> {
    let start = Instant::now();
    while client.status(id)? == "pending" {
        if start.elapsed() > WAIT {
            eprintln!("  {id} wird noch gelesen, weiter");
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [db, root, url, name] = &args[..] else {
        bail!("Aufruf: uwudocs-papra-import <papra db.sqlite> <papra documents-Ordner> <server-url> <konto>");
    };
    let password = std::env::var("UWUDOCS_PASSWORD").context("UWUDOCS_PASSWORD fehlt")?;
    let db = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let docs = papra_documents(&db)?;

    let pin = std::env::var("UWUDOCS_PIN").ok();
    let client = Client::connect(url, pin.as_deref())?;
    println!("Server-Schlüssel {}", client.server_key());
    client.login(name, &password)?;
    let existing: HashSet<(String, i64)> =
        client.documents()?.into_iter().map(|d| (d.filename, d.created_at)).collect();

    let (mut imported, mut skipped, mut failed) = (0, 0, 0);
    let mut reading = VecDeque::new();
    for (i, doc) in docs.iter().enumerate() {
        let n = format!("[{}/{}] {}", i + 1, docs.len(), doc.name);
        if existing.contains(&(doc.name.clone(), doc.created_at)) {
            skipped += 1;
            continue;
        }
        let result = read_file(Path::new(root), doc)
            .and_then(|bytes| Ok(client.upload_dated(&doc.name, &doc.mime_type, &bytes, Some(doc.created_at))?));
        match result {
            Ok(id) => {
                println!("{n}");
                imported += 1;
                reading.push_back(id);
            }
            Err(e) => {
                eprintln!("{n}: {e:#}");
                failed += 1;
            }
        }
        if reading.len() >= IN_FLIGHT {
            wait_read(&client, &reading.pop_front().expect("not empty"))?;
        }
    }
    for id in reading {
        wait_read(&client, &id)?;
    }
    println!("Fertig: {imported} übernommen, {skipped} schon vorhanden, {failed} fehlgeschlagen");
    if failed > 0 {
        bail!("{failed} Dokumente nicht übernommen");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_live_documents_and_guards_files() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE documents (name TEXT, original_name TEXT, original_storage_key TEXT, mime_type TEXT,
                original_size INTEGER, created_at INTEGER, is_deleted INTEGER, file_encryption_key_wrapped TEXT);
             INSERT INTO documents VALUES
                ('2024-03 – Rechnung.pdf', '0001.pdf', 'org/0001.pdf', 'application/pdf', 5, 1700000000123, 0, NULL),
                ('weg.pdf', '0002.pdf', 'org/0002.pdf', 'application/pdf', 1, 1600000000000, 1, NULL),
                ('', '0003.png', '../0003.png', 'image/png', 1, 1600000000000, 0, NULL);",
        )
        .unwrap();
        let docs = papra_documents(&db).unwrap();
        assert_eq!(docs.len(), 2);
        assert_eq!((docs[0].name.as_str(), docs[0].created_at), ("0003.png", 1_600_000_000));
        assert_eq!((docs[1].name.as_str(), docs[1].created_at), ("2024-03 – Rechnung.pdf", 1_700_000_000));

        let dir = std::env::temp_dir().join(format!("papra-import-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("org")).unwrap();
        std::fs::write(dir.join("org/0001.pdf"), b"%PDF-").unwrap();
        assert_eq!(read_file(&dir, &docs[1]).unwrap(), b"%PDF-");
        assert!(read_file(&dir, &docs[0]).is_err(), "path outside the folder");
        std::fs::write(dir.join("org/0001.pdf"), b"%PDF").unwrap();
        assert!(read_file(&dir, &docs[1]).is_err(), "wrong size");
        std::fs::remove_dir_all(dir).unwrap();

        db.execute("UPDATE documents SET file_encryption_key_wrapped = 'k'", []).unwrap();
        assert!(papra_documents(&db).is_err());
    }
}

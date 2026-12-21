//! SQLite schema. Each entry in MIGRATIONS runs once, in order; PRAGMA user_version counts them.

use std::path::Path;

use rusqlite::Connection;

const MIGRATIONS: &[&str] = &[
    // 1: accounts. The data key exists only wrapped: under the password and under the recovery key.
    // Unwrapping it with the password is also the login check, so there is no separate hash.
    "CREATE TABLE users (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        is_admin INTEGER NOT NULL DEFAULT 0,
        key_by_password TEXT NOT NULL,
        key_by_recovery BLOB NOT NULL,
        created_at INTEGER NOT NULL DEFAULT (unixepoch())
    ) STRICT;
    CREATE TABLE documents (
        id TEXT PRIMARY KEY,
        owner INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        size INTEGER NOT NULL,
        meta BLOB NOT NULL,
        created_at INTEGER NOT NULL DEFAULT (unixepoch())
    ) STRICT;
    CREATE INDEX documents_owner ON documents(owner, created_at);",
    // 2: text and recognised fields, sealed together; status says how far processing got.
    "ALTER TABLE documents ADD COLUMN status TEXT NOT NULL DEFAULT 'pending';
    ALTER TABLE documents ADD COLUMN extracted BLOB;",
    // 3: intake agent. Key pair per user (secret sealed with the data key), upload tokens as
    // hashes, files waiting sealed until the owner logs in.
    "ALTER TABLE users ADD COLUMN intake_public BLOB;
    ALTER TABLE users ADD COLUMN intake_secret BLOB;
    CREATE TABLE intake_tokens (
        hash BLOB PRIMARY KEY,
        owner INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        created_at INTEGER NOT NULL DEFAULT (unixepoch())
    ) STRICT;
    CREATE TABLE inbox (
        id TEXT PRIMARY KEY,
        owner INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        created_at INTEGER NOT NULL DEFAULT (unixepoch())
    ) STRICT;
    CREATE INDEX inbox_owner ON inbox(owner, created_at);",
    // 4: the person's areas (Privat, Firma …), sealed with the data key.
    "ALTER TABLE users ADD COLUMN areas BLOB;",
    // Kept logins: the data key wrapped with a key derived from the token, which only the
    // browser holds. id is another hash of the token.
    "CREATE TABLE sessions (
        id BLOB PRIMARY KEY,
        user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        wrapped BLOB NOT NULL,
        last_used INTEGER NOT NULL
    );",
    // 6: PDFs with bytes before their header and the like are read now: try unreadable ones again.
    "UPDATE documents SET status = 'pending' WHERE status = 'unreadable';",
    // 7: the bin (kept 30 days), how far scan preparation got (see `documents::PREPARED`), and
    // the person's cars, sealed with the data key.
    "ALTER TABLE documents ADD COLUMN trashed_at INTEGER;
    ALTER TABLE documents ADD COLUMN prepared INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE users ADD COLUMN vehicles BLOB;",
    // 8: scans that failed while many were read at once: try them again (they read fine alone).
    "UPDATE documents SET status = 'pending' WHERE status = 'unreadable';",
    // 9: the person's Immich (address, API key, album), sealed with the data key; and scans with
    // photos only (unreadable until now) read again.
    "ALTER TABLE users ADD COLUMN immich BLOB;
    UPDATE documents SET status = 'pending' WHERE status = 'unreadable';",
    // 10: importer (see `imports`): its state sealed with the data key, what it has looked at as
    // keyed hashes, and its suggestions (sealed, with a sealed preview picture).
    "ALTER TABLE users ADD COLUMN imports BLOB;
    CREATE TABLE import_seen (
        owner INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        hash BLOB NOT NULL,
        PRIMARY KEY (owner, hash)
    ) WITHOUT ROWID;
    CREATE TABLE import_suggestions (
        id TEXT PRIMARY KEY,
        owner INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        sealed BLOB NOT NULL,
        picture BLOB NOT NULL,
        created_at INTEGER NOT NULL DEFAULT (unixepoch())
    ) STRICT;
    CREATE INDEX import_suggestions_owner ON import_suggestions(owner, created_at);",
    // 11: how far the search for scanner streaks got (see `documents::STREAKS`).
    "ALTER TABLE documents ADD COLUMN streaks INTEGER NOT NULL DEFAULT 0;",
    // 12: the data key once more, wrapped with the server's storage key (`storage-key`), so intake
    // and recognition run without a session. Filled at setup and at each person's next login.
    // What agents handed in lately, for the daily limit (see `intake::MAX_PER_DAY`).
    "ALTER TABLE users ADD COLUMN key_by_server BLOB;
    CREATE TABLE intake_log (
        owner INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        bytes INTEGER NOT NULL,
        at INTEGER NOT NULL DEFAULT (unixepoch())
    ) STRICT;
    CREATE INDEX intake_log_owner ON intake_log(owner, at);",
    // 13: Office files, HEIC photos and Outlook mails are read now: try unreadable ones again.
    "UPDATE documents SET status = 'pending' WHERE status = 'unreadable';",
];

pub fn open(path: &Path) -> anyhow::Result<Connection> {
    let mut conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;")?;
    migrate(&mut conn)?;
    Ok(conn)
}

fn migrate(conn: &mut Connection) -> anyhow::Result<()> {
    let done: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let done = usize::try_from(done)?;
    anyhow::ensure!(done <= MIGRATIONS.len(), "database is from a newer UwUDocs (schema {done})");
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(done) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", i64::try_from(i + 1)?)?;
        tx.commit()?;
    }
    Ok(())
}

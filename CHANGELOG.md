# Changelog

## Unreleased

- Server-Grundgerüst: SQLite mit Migrationen, `/healthz`, Docker-Image, CI.
- Verschlüsselung at rest: Datenschlüssel je Nutzer, mit Passwort (Argon2id) und Wiederherstellungsschlüssel verpackt.
- Erstes Konto, Login, Wiederherstellung; Dokumente hochladen, auflisten, herunterladen, löschen (verschlüsselt).
- Transport-Verschlüsselung zusätzlich zu TLS: Die API ist nur über `POST /api/sealed` erreichbar (HPKE an den Server-Schlüssel, Antwort mit exportiertem Schlüssel, Schutz gegen Wiederholung).

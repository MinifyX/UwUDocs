# Changelog

## Unreleased

- Server-Grundgerüst: SQLite mit Migrationen, `/healthz`, Docker-Image, CI.
- Verschlüsselung at rest: Datenschlüssel je Nutzer, mit Passwort (Argon2id) und Wiederherstellungsschlüssel verpackt.
- Erstes Konto, Login, Wiederherstellung; Dokumente hochladen, auflisten, herunterladen, löschen (verschlüsselt).
- Transport-Verschlüsselung zusätzlich zu TLS: Die API ist nur über `POST /api/sealed` erreichbar (HPKE an den Server-Schlüssel, Antwort mit exportiertem Schlüssel, Schutz gegen Wiederholung).
- Sitzungen enden nach 24 h ohne Nutzung; nach 5 falschen Passwörtern wird der Name zunehmend lange gesperrt (max. 1 h).
- Security-Review: erstes Konto nur mit Einmal-Code aus dem Log, Login-Versuche vor der Passwortprüfung gezählt, Längengrenzen, Speicherbudget für versiegelte Anfragen, Fehler ebenfalls versiegelt, Datenordner 0700, `mem_limit` in compose.
- Erkennung auf dem Server: Text aus PDFs (pdftotext) oder per OCR (Tesseract, Scans über pdftoppm), alles über stdin/stdout ohne Dateien. Ohne KI erkannt: Art (Arztrechnung, Arztbericht, Rechnung), Absender, Arzt, Datum, Fälligkeit, Betrag, IBAN, Rechnungsnummer, Titel. Text und Felder verschlüsselt gespeichert; Felder korrigierbar; Suche über Name, Titel und Text.

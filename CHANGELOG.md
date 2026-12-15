# Changelog

## Unreleased

- Bereiche (z. B. Privat, Firma, Twitch): frei anlegbar, jedes Dokument liegt in genau einem oder keinem. Automatisch einsortiert nach den Wörtern des Bereichs, sonst wie von Hand einsortierte Dokumente desselben Absenders oder mit ähnlichem Text; Filter in der Liste, Auswahl im Dokument. Bereichsliste und Zuordnung verschlüsselt gespeichert (Migration 4).
- Erkennung neu: neue Arten Lohnabrechnung, Steuer, Vertrag & Vollmacht, Versicherung, Bescheinigung; Punkte je Stichwort (Kopfbereich zählt doppelt, GOÄ/GOZ stark) statt Zählen; Arztrechnung/Arzt-Unterlagen nur mit echtem Arztbezug, sonst „Sonstiges“. Arzt nur bei Arzt-Arten, Betrag nur bei Rechnungen. Bestehende, nicht korrigierte Dokumente werden beim nächsten Login neu eingeordnet (`Extracted.version`).
- Dokumentliste scrollt im eigenen Bereich und wird nicht mehr abgeschnitten.
- Weboberfläche nutzt die volle Fensterbreite, Vorschau größer.
- Eingangs-Agent erkennt Office- und weitere übliche Formate (Word, Excel, PowerPoint, OpenDocument, Pages/Numbers/Keynote, RTF, CSV, E-Mail, HEIC, WebP, GIF, BMP …); OCR liest jetzt auch GIF und BMP.
- Weboberfläche übersichtlicher: Liste links nach Monaten gruppiert mit Filter nach Art (mit Anzahl), Dokument rechts mit Vorschau (PDF, Bilder, Text) statt im Dialog; auf dem Handy wechseln Liste und Dokument. Unlesbare Dokumente zeigen ihren Dateinamen statt „Dokument“. CSP erlaubt dafür `frame-src blob:`.
- App-Icon: rosa Dokument mit UwU-Gesicht und Schloss auf dunklem Grund, als Favicon/Touch-Icon im Web, Adaptive Icon unter Android, App-Icon unter iOS.
- Eingangs-Agent (`uwudocs-agent`, im Server-Image): beobachtet einen Ordner (NAS, Scanner) und schickt neue Dateien versiegelt an den Eingangsschlüssel des Kontos. Der Server kann sie erst lesen, wenn du angemeldet bist; dann werden sie zu normalen Dokumenten (sofort, wenn du gerade angemeldet bist). Der Agent kennt dein Passwort nicht, nur ein Upload-Token (`pair`), alle Tokens lassen sich sperren. Gesendetes landet in `fertig/`, Abgelehntes in `fehler/`.
- Papra-Import (`uwudocs-papra-import`): liest Papras Datenbank und Dokumentordner direkt (nur lesend, Papra muss nicht laufen) und lädt jedes Dokument mit Papra-Namen und -Datum über die versiegelte API hoch; ein zweiter Lauf überspringt Vorhandenes. Uploads können dafür ihr Datum mitbringen (`X-Created-At`).
- Mobil-App für iOS und Android (Rust/Slint, `apps/mobile`): Verbinden mit gepinntem Server-Schlüssel, Konto einrichten, Anmelden, Wiederherstellen, Dokumente auflisten, suchen, öffnen, löschen und hochladen; Scannen über die VisionKit-Dokumentkamera (iOS, Seiten als PDF) bzw. den ML Kit Document Scanner (Android).
- Server-Grundgerüst: SQLite mit Migrationen, `/healthz`, Docker-Image, CI.
- Verschlüsselung at rest: Datenschlüssel je Nutzer, mit Passwort (Argon2id) und Wiederherstellungsschlüssel verpackt.
- Erstes Konto, Login, Wiederherstellung; Dokumente hochladen, auflisten, herunterladen, löschen (verschlüsselt).
- Transport-Verschlüsselung zusätzlich zu TLS: Die API ist nur über `POST /api/sealed` erreichbar (HPKE an den Server-Schlüssel, Antwort mit exportiertem Schlüssel, Schutz gegen Wiederholung).
- Sitzungen enden nach 24 h ohne Nutzung; nach 5 falschen Passwörtern wird der Name zunehmend lange gesperrt (max. 1 h).
- Security-Review: erstes Konto nur mit Einmal-Code aus dem Log, Login-Versuche vor der Passwortprüfung gezählt, Längengrenzen, Speicherbudget für versiegelte Anfragen, Fehler ebenfalls versiegelt, Datenordner 0700, `mem_limit` in compose.
- Erkennung auf dem Server: Text aus PDFs (pdftotext) oder per OCR (Tesseract, Scans über pdftoppm), alles über stdin/stdout ohne Dateien. Ohne KI erkannt: Art (Arztrechnung, Arztbericht, Rechnung), Absender, Arzt, Datum, Fälligkeit, Betrag, IBAN, Rechnungsnummer, Titel. Text und Felder verschlüsselt gespeichert; Felder korrigierbar; Suche über Name, Titel und Text.
- Security-Review Erkennung: höchstens 32 wartende Dokumente, 5 min je Dokument, Ausgabe- und Bildgrößen begrenzt, Text max. 1 MB, Suche lädt Dokumente einzeln, Korrekturen werden nicht überschrieben, liegengebliebene Dokumente werden beim nächsten Login gelesen, Basis-Images gepinnt.
- Login-Sperre pro Adresse (5 Versuche) und lockerer pro Name (20 Versuche); die echte Adresse kommt von Caddy (`UWUDOCS_TRUSTED_PROXY`, `X-Real-IP`).

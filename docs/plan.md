# UwUDocs – Plan

Selbst gehosteter, Ende-zu-Ende-verschlüsselter Dokumentenserver für Rechnungen,
Arztrechnungen, Arztberichte und andere wichtige Dokumente. Teil der UwUSuite.
Löst Papra ab.

Stand: 14.12.2026. Entscheidungen von Mini sind mit **(M)** markiert.

## Ziele

- Immer verschlüsselt gespeichert und immer Ende-zu-Ende verschlüsselt übertragen **(M)**.
- Zugriff von überall: Server im Docker hinter Caddy **(M)**.
- Mehrere Nutzer: Familie, Partner, geteilte Ordner **(M)**.
- Native Rust-Apps für iOS und Android **(M)**. Am Computer läuft alles übers Webinterface **(M)**,
  eine Desktop-App gibt es nicht (Entscheidung 14.12.; die GPUI-App aus PR #1 wurde wieder entfernt).
- Erkennung läuft auf dem Server ohne KI **(M)**. KI ist optional: lokal (OpenAI-kompatibel, z. B. llama.cpp)
  oder extern (Anthropic, OpenAI …) nur mit deutlicher Warnung **(M)**.
- Eingang: Handy-Scan, Upload, NAS-Ordner, Scanner, UwUMail (Knopf + automatisch) **(M)**.
- Zahlungsfrist-Erinnerung und Steuer-Export der Krankheitskosten **(M)**.
  Erstattungs-Tracking (Krankenkasse/PKV) erst später **(M)**.
- Login: UwUAuth (OIDC) und eigene Konten für Leute ohne UwUAuth **(M)**.
- UwUSuite-Design überall **(M)**. Repo bleibt öffentlich (AGPL-3.0) **(M)**.

## Sicherheitsmodell

Entscheidung **(M)** 14.12.: Zwischen App und Server wird Ende-zu-Ende verschlüsselt übertragen.
Der Server darf entschlüsseln und erledigt OCR, Erkennung und Suche selbst. Gespeichert ist
alles verschlüsselt.

Transport:

- TLS über Caddy, darunter eine eigene Verschlüsselung zwischen App und Server: Die App kennt
  den öffentlichen Schlüssel des Servers (beim ersten Verbinden gepinnt) und verschlüsselt
  Anfragen und Antworten zusätzlich (HPKE, RFC 9180). Ein TLS-Proxy oder ein falsches
  Zertifikat sieht dann nur Chiffretext.

Speicherung:

- Jeder Nutzer hat einen eigenen Datenschlüssel. Er liegt nur verpackt auf dem Server:
  einmal mit dem Passwort (Argon2id bzw. OPAQUE beim eigenen Login), einmal mit dem
  Wiederherstellungsschlüssel. Beim Anmelden entsperrt der Server ihn für die Sitzung, nur im
  Arbeitsspeicher.
- Dokumente, Metadaten (Titel, Betrag, Frist, Arzt, OCR-Text) und der Suchindex liegen mit
  diesem Schlüssel verschlüsselt (XChaCha20-Poly1305, große Dateien in Blöcken). Platte,
  Datenbank und Backups enthalten keinen Klartext. Auch ein Admin kommt ohne Passwort nicht an
  fremde Dokumente.
- Geteilte Ordner haben einen eigenen Ordnerschlüssel, für jedes Mitglied mit dessen
  Schlüsselpaar verpackt. Entfernen = Ordnerschlüssel rotieren.
- Wiederherstellungsschlüssel zum Ausdrucken bei der Einrichtung, mit klarem Hinweis: Ohne
  Passwort und ohne diesen Schlüssel sind die Daten weg **(M)**.
- Grenze: Wer den laufenden Server übernimmt, während ein Nutzer angemeldet ist, kann dessen
  Daten lesen.

Eingang ohne Sitzung (NAS-Ordner, Scanner, UwUMail automatisch): Der **Eingangs-Agent**
**(M)** verschlüsselt neue Dateien mit dem öffentlichen Schlüssel des Nutzers. OCR und
Erkennung macht der Server, sobald der Nutzer das nächste Mal angemeldet ist.

Erinnerungen: Fristen-Erinnerungen per Mail/Push brauchen die Frist ohne Sitzung. Deshalb liegt
nur das Fälligkeitsdatum (ohne Inhalt) zusätzlich im Klartext; die Apps erinnern außerdem lokal.

## Erkennung ohne KI

Eigene Pipeline auf dem Server (`uwudocs-recognize`), Vorbilder aus öffentlichen Repos
(paperless-ngx: Matching-Regeln + Klassifikator, Papra: Tagging-Regeln, invoice2data:
Vorlagen je Absender):

1. Text: eingebetteten PDF-Text nutzen, sonst OCR auf dem Server (Tesseract 5 im Image wie bei
   UwUMail Server; `ocrs` als reiner Rust-Kandidat prüfen).
2. Felder per Regeln: Beträge, IBAN, Rechnungsnummer, Datum, Fälligkeit, Absender, Arzt,
   GOÄ-Ziffern, Diagnosen-Hinweise.
3. Kategorie per eigenen Regeln + kleinem lokalem Klassifikator, der aus Korrekturen lernt.
4. Optional KI (lokal oder extern) zum Verbessern, nie Pflicht.

## Architektur

```
crates/
  uwudocs-crypto      Schlüssel, HPKE, Datei-Verschlüsselung (auch WASM)
  uwudocs-core        API-Client mit Transport-Verschlüsselung, lokaler Cache (auch WASM)
  uwudocs-recognize   OCR + Erkennung + Steuer-Export
  uwudocs-server      axum + SQLite (rusqlite), Blobs im Dateisystem; Auth, Ordner, Freigaben,
                      OCR, Erkennung, Suche (tantivy, Index verschlüsselt)
  uwudocs-agent       Eingangs-Agent (NAS-Ordner, Scanner, UwUMail)
  uwudocs-wasm        Transport aus core/crypto für die Weboberfläche (wasm-bindgen)
apps/
  mobile              Slint – iOS, Android; Kamera-Scan über VisionKit / ML Kit
web/                  Vite/React + @uwusuite/design, Kern als WASM; auch Admin
```

Mobil-Toolkit: Slint läuft auf iOS/Android (iOS seit 1.12, Safe Area
seit 1.15), bleibt Rust und teilt sich den Kern. Die Dokumentenkamera braucht dünnen
nativen Kleber (Swift/Kotlin), das Scannen selbst können die Systeme am besten.

Server-Login: OIDC (UwUAuth) und eigene Konten (OPAQUE-Passwort, Passkeys, TOTP).
Bei OIDC fragt die App zusätzlich das Schlüssel-Passwort ab, weil OIDC keine Schlüssel liefert.

UwUMail-Integration: Knopf „In UwUDocs ablegen“ für Anhänge und „Mail als Dokument
speichern“ (Mail als PDF/A mit Original-.eml als Anhang). Automatisch über den Eingangs-Agent
mit Erkennung, später.

## Meilensteine

1. **M1 Kern + Server:** Crypto-Crate mit Tests, Server mit eigenen Konten, Ordnern,
   Upload/Download von Chiffretext, Docker-Image, CI.
2. **M2 Erkennung:** OCR und Erkennung ohne KI auf dem Server.
3. **M3 Papra-Import:** `crates/uwudocs-papra-import` liest Papras SQLite und Dokumentordner direkt
   (nur lesend) und lädt über die versiegelte API hoch, mit Name und Datum. Papra-Tags, eigene Felder
   und Notizen werden nicht übernommen (UwUDocs hat dafür noch keine Felder).
4. **M4 Teilen + Familie:** Einladungen, geteilte Ordner, Schlüsselrotation; UwUAuth-Login.
5. **M5 Mobil:** Slint-App mit Kamera-Scan, lokale Erinnerungen. Stand: App für iOS und Android
   (`apps/mobile`) mit Verbinden, Konto, Liste, Suche, Öffnen, Löschen, Upload und Scan; offen sind
   lokale Erinnerungen und der Scan-Test auf einem echten iPhone.
6. **M6 Web:** WASM-Kern + Weboberfläche + Admin.
7. **M7 Eingangs-Agent:** NAS-Ordner, Scanner; UwUMail-Knopf + Mail als Dokument. Stand: Ordner-Agent
   fertig (`crates/uwudocs-agent`, `POST /api/intake` mit Upload-Token, Schlüsselpaar je Nutzer,
   Geheimteil mit dem Datenschlüssel versiegelt; Warteschlange `inbox/`, max. 1000 Dateien).
   UwUMail: Server legt nur ab (mit `source`), der Client liest mit eigener Anmeldung
   (`docs/uwumail.md`).
8. **M8 Extras:** Steuer-Export Krankheitskosten, optionale KI, Server-Erinnerungen.

Später: Erstattungs-Tracking (Krankenkasse/PKV).

## Offene Punkte

- Login-Sperre zählt bisher nur pro Name: Wer den Namen kennt, kann das Konto bis zu 1 h am Stück
  sperren (der Wiederherstellungsschlüssel hebt die Sperre auf). Mit der Caddy-Einrichtung auch pro
  Absender-IP zählen (Header vom vertrauten Proxy).
- Weboberfläche (`web/`, Stand 14.12.): vom Server unter `/` ausgeliefert (`UWUDOCS_WEB_DIR`, im
  Image `/web`), CSP nur 'self' + `wasm-unsafe-eval`. Versiegeln/Öffnen läuft in `uwudocs-wasm`
  (gleicher Rust-Code wie die Apps). Der Server-Schlüssel wird im Browser gepinnt (localStorage),
  die Sitzung gilt pro Tab (sessionStorage). Grenze: Die Seite selbst kommt vom selben Server; der
  Pin schützt nur vor einem Schlüsseltausch nach dem ersten Besuch. Funktionen: erstes Konto,
  Anmelden, Wiederherstellen, Liste + Volltextsuche, Hochladen per Ziehen, Öffnen/Herunterladen
  (HTML/SVG nie im Tab, nur als Download), Felder korrigieren, Löschen. Offen: Ordner, Admin.

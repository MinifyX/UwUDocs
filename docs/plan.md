# UwUDocs – Plan

Selbst gehosteter, Ende-zu-Ende-verschlüsselter Dokumentenserver für Rechnungen,
Arztrechnungen, Arztberichte und andere wichtige Dokumente. Teil der UwUSuite.
Löst Papra ab.

Stand: 14.12.2026, Entwurf. Entscheidungen von Mini sind mit **(M)** markiert.

## Ziele

- Immer verschlüsselt gespeichert und immer Ende-zu-Ende verschlüsselt übertragen **(M)**.
- Zugriff von überall: Server im Docker hinter Caddy **(M)**.
- Mehrere Nutzer: Familie, Partner, geteilte Ordner **(M)**.
- Native Rust-Clients für macOS, Windows, Linux, iOS, Android **(M)**, dazu ein Webinterface **(M)**.
- Erkennung läuft lokal ohne KI. KI ist optional: lokal (OpenAI-kompatibel, z. B. llama.cpp)
  oder extern (Anthropic, OpenAI …) nur mit deutlicher Warnung **(M)**.
- Eingang: Handy-Scan, Upload, NAS-Ordner, Scanner, UwUMail (Knopf + automatisch) **(M)**.
- Zahlungsfrist-Erinnerung und Steuer-Export der Krankheitskosten **(M)**.
  Erstattungs-Tracking (Krankenkasse/PKV) erst später **(M)**.
- Login: UwUAuth (OIDC) und eigene Konten für Leute ohne UwUAuth **(M)**.
- UwUSuite-Design überall **(M)**. Repo bleibt öffentlich (AGPL-3.0) **(M)**.

## Sicherheitsmodell: Zero-Knowledge-Server

Der Server speichert nur Chiffretext und sieht nie Inhalte, Titel oder Dateinamen.
Alles, was Inhalte braucht (OCR, Erkennung, Suche, KI), läuft auf den Geräten im
gemeinsamen Rust-Kern.

Schlüssel:

- Jeder Nutzer hat ein Schlüsselpaar (X25519 + Ed25519). Der private Schlüssel liegt
  nur verschlüsselt auf dem Server, geschützt durch ein Schlüssel-Passwort (Argon2id)
  bzw. beim eigenen Login direkt durch OPAQUE (Passwort erreicht den Server nie).
- Jedes Gerät hat ein eigenes Schlüsselpaar; neue Geräte werden von einem bestehenden
  Gerät oder per Schlüssel-Passwort freigeschaltet.
- Wiederherstellungsschlüssel zum Ausdrucken. Ohne ihn und ohne Passwort sind die Daten weg.
- Jeder Ordner hat einen Ordnerschlüssel, jedes Dokument einen eigenen Dateischlüssel
  (XChaCha20-Poly1305, Datei in Blöcken für große PDFs). Der Ordnerschlüssel ist per HPKE
  (RFC 9180) für jedes Mitglied verpackt. Teilen = Ordnerschlüssel für ein weiteres Mitglied
  verpacken. Entfernen = Ordnerschlüssel rotieren.
- Metadaten (Titel, Betrag, Frist, Arzt, Kategorie, OCR-Text) liegen verschlüsselt neben
  dem Dokument. Der Server kennt nur IDs, Größen, Zeitstempel und Ordner-Mitgliedschaft.
- Suche: Jedes Gerät hält einen lokalen, verschlüsselten Suchindex (tantivy) und baut ihn
  aus den Metadaten auf.
- Transport: TLS über Caddy, darunter die E2E-Verschlüsselung.

Eingang ohne Gerät (NAS-Ordner, Scanner, UwUMail automatisch): Ein **Eingangs-Agent**
(eigenes kleines Programm, im selben Compose-Stack oder auf dem NAS) ist ein normales
Gerät mit eigenem Schlüssel. Er liest neue Dateien, erkennt sie, verschlüsselt sie für den
Eingangsordner und löscht den Klartext. Der Server selbst bleibt dabei blind.

Webinterface: Der Rust-Kern läuft als WebAssembly im Browser. Grenze: Ein Browser lädt den
Code bei jedem Besuch vom Server, ein kompromittierter Server könnte also manipulierten Code
ausliefern. Die nativen Apps haben dieses Problem nicht. Gegenmaßnahmen: strenge CSP, SRI,
reproduzierbarer Build mit veröffentlichtem Hash.

Erinnerungen: Fristen kennt nur das Gerät. Die Apps planen lokale Benachrichtigungen.
Optional pro Dokument: Frist als einzigen Klartext-Wert an den Server geben, damit er per
Mail/Push erinnert (mit Hinweis).

## Erkennung ohne KI

Eigene Pipeline im Kern (`uwudocs-recognize`), Vorbilder aus öffentlichen Repos
(paperless-ngx: Matching-Regeln + Klassifikator, Papra: Tagging-Regeln, invoice2data:
Vorlagen je Absender):

1. Text: eingebetteten PDF-Text nutzen, sonst OCR (Tesseract 5 über Bindings; `ocrs` als
   reiner Rust-Kandidat prüfen). Mobil: auch die OCR des Systems (Vision / ML Kit).
2. Felder per Regeln: Beträge, IBAN, Rechnungsnummer, Datum, Fälligkeit, Absender, Arzt,
   GOÄ-Ziffern, Diagnosen-Hinweise.
3. Kategorie per eigenen Regeln + kleinem lokalem Klassifikator, der aus Korrekturen lernt.
4. Optional KI (lokal oder extern) zum Verbessern, nie Pflicht.

## Architektur

```
crates/
  uwudocs-crypto      Schlüssel, HPKE, Datei-Verschlüsselung (auch WASM)
  uwudocs-core        API-Client, Sync, lokaler Speicher, Suchindex (auch WASM)
  uwudocs-recognize   OCR + Erkennung + Steuer-Export
  uwudocs-server      axum + SQLite (rusqlite), Blobs im Dateisystem; Auth, Ordner, Freigaben
  uwudocs-agent       Eingangs-Agent (NAS-Ordner, Scanner, UwUMail)
apps/
  desktop             GPUI über uwu-gpui (UwUSuite-Design) – macOS, Windows, Linux
  mobile              Slint – iOS, Android; Kamera-Scan über VisionKit / ML Kit
web/                  Vite/React + @uwusuite/design, Kern als WASM; auch Admin
```

Mobil-Toolkit: GPUI läuft nicht auf iOS/Android. Slint läuft dort (iOS seit 1.12, Safe Area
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
2. **M2 Desktop-App:** Anmelden, Ordner, Upload, Ansicht, Suche, Erkennung ohne KI.
3. **M3 Papra-Import:** Export aus Papra (API) → verschlüsselt in UwUDocs.
4. **M4 Teilen + Familie:** Einladungen, geteilte Ordner, Schlüsselrotation; UwUAuth-Login.
5. **M5 Mobil:** Slint-App mit Kamera-Scan, lokale Erinnerungen.
6. **M6 Web:** WASM-Kern + Weboberfläche + Admin.
7. **M7 Eingangs-Agent:** NAS-Ordner, Scanner; UwUMail-Knopf + Mail als Dokument.
8. **M8 Extras:** Steuer-Export Krankheitskosten, optionale KI, Server-Erinnerungen.

Später: Erstattungs-Tracking (Krankenkasse/PKV).

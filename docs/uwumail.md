# UwUMail → UwUDocs

Zwei getrennte Wege:

- **Ablegen (UwUMail-Server, nur schreiben):** Der Server legt Mails und Anhänge über den
  bestehenden Eingang (`/api/intake`) ab, ohne dort etwas lesen zu können. Er bekommt nur ein
  Upload-Token und den Eingangs-Public-Key, nie eine Sitzung.
- **Lesen (UwUMail-Desktop-Client, eigene Anmeldung):** Der Client meldet sich selbst mit Name und
  Passwort bei UwUDocs an (`uwudocs-core`, siehe „Dokumente im Client“), behält das
  Sitzungs-Token auf dem Gerät und zeigt die Dokumente in seiner Ansicht „Dokumente“. Der
  UwUMail-Server sieht davon nichts.

## Kopplung

Angemeldet in UwUDocs: Menü „Verbindungen“ → „Mit UwUMail verbinden“. Die Web-Oberfläche ruft
`POST /api/intake/pair` (liefert `{token, public_key}`) und zeigt einmal den Verbindungscode:

```
uwudocs1:<base64url ohne Padding von JSON>
{"url": "https://docs.example.com", "key": "<Server-Transportschlüssel, hex, 32 Byte>",
 "token": "<Eingangs-Token>", "intake": "<Eingangs-Public-Key des Besitzers, hex, 32 Byte>"}
```

UwUDocs speichert nur den Hash des Tokens. „Verbindungen trennen“ (`POST /api/intake/revoke`)
sperrt alle Tokens, auch die des Scanner-/NAS-Agenten.

## Datei ablegen

1. `IntakeHead` (siehe `crates/uwudocs-core/src/wire.rs`) mit Dateiname, Content-Type,
   `created_at` und optional `source` bauen, `frame(head, bytes)` per HPKE an `intake` versiegeln.
   `source` sagt, woher die Datei kommt: `uwumail:<emailId>` für eine ganze Mail,
   `uwumail:<emailId>/<blobId>` für einen Anhang (IDs nur `[A-Za-z0-9_-]`, je 1–255 Zeichen, sonst
   verwirft UwUDocs nur die Angabe, nicht die Datei). Ältere UwUDocs-Server ignorieren das Feld.
2. Als API-Aufruf `POST /api/intake` mit Header `X-Intake-Token: <token>` durch die versiegelte Tür:
   `RequestHead {method, path, headers, ts}` + Body framen, an `key` versiegeln und an
   `{url}/api/sealed` posten (Content-Length Pflicht).
3. Antwort mit dem exportierten Antwortschlüssel öffnen (`decrypt_chunked`), `ResponseHead`
   prüfen: 2xx heißt angenommen.

Referenz: `crates/uwudocs-core/src/client.rs` (`send_to_inbox`, `call`),
`crates/uwudocs-crypto/src/{lib.rs,transport.rs}` (HPKE X25519-HKDF-SHA256 / HKDF-SHA256 /
ChaCha20-Poly1305, Chunks mit XChaCha20-Poly1305).

Die Datei wird sofort zum Dokument und gelesen, auch wenn der Besitzer nicht angemeldet ist (der
Server hält seinen Datenschlüssel, siehe `docs/plan.md`, Sicherheitsmodell). Nur Konten, die sich
seit 0.6.0 noch nicht angemeldet haben, warten versiegelt bis zur nächsten Anmeldung.
Ganze Mails als `message/rfc822` (`.eml`) schicken: UwUDocs liest Von, An, Datum, Betreff und
den Text (HTML als Text) für Erkennung und Suche, die `.eml` bleibt das Dokument.

## Dokumente im Client

Der Client bindet `uwudocs-core` als Git-Abhängigkeit (fester `rev`) ein, nur blockierend
(`ureq`), also in einem eigenen Thread bzw. `spawn_blocking` aufrufen:

```rust
use uwudocs_core::{Area, Client, Document, Error};

// Erstkontakt: Schlüssel pinnen und speichern; danach immer mit Some(pin).
let c = Client::connect(url, pin.as_deref())?;           // Err(Error::KeyChanged) bei anderem Schlüssel
let pin: String = c.server_key();
c.login(name, password)?;                                 // Err(Error::Unauthorized | TooManyAttempts)
let token = c.token();                                    // Option<Zeroizing<String>> → Schlüsselbund
c.set_token(&stored);                                     // stored: &str aus dem Schlüsselbund
c.logged_in() -> bool;
c.logout()?;

c.documents()? -> Vec<Document>;                          // neueste zuerst
c.areas()? -> Vec<Area>;
c.set_area(&id, Some(&ids))?;                             // Some(&[]) = in keinem, None = wieder automatisch
c.download(&id)? -> Zeroizing<Vec<u8>>;
c.delete(&id)?;
c.status(&id)? -> String;
```

Jede Antwort `Error::Unauthorized` heißt: Sitzung vorbei (Abmelden, 30 Tage ohne Nutzung,
Wiederherstellung), Token löschen und neu anmelden. Sitzungen überstehen Neustarts des Servers.

`Document` (JSON aus `GET /api/documents`): `id`, `filename`, `content_type`, `created_at`
(Unix-Sekunden), `status` (`pending` | `done` | `unreadable`), `fields` (JSON oder `null`:
`kind`, `title`, `sender`, `doctor`, `date`, `due`, `total_cents`, `iban`, `invoice_number`),
`areas` (Bereichs-IDs), `area_by_hand`, `source` (siehe oben, sonst `null`).
`Area` (aus `GET /api/areas`): `id`, `name`, `words`.
`GET /api/documents/{id}/details` liefert ebenfalls `source`.
`source` kann jeder setzen, der ein Eingangs-Token hat (auch der NAS-Agent): der Client prüft es
streng (`uwumail:<id>` oder `uwumail:<id>/<blobId>`) und sucht die Mail nur im eigenen JMAP-Konto.

## Link in die Weboberfläche

`<url>/#/d/<id>` öffnet das Dokument `<id>` (64 Hex-Zeichen, klein) in der Weboberfläche,
nach der Anmeldung, sobald es in der Liste steht. Danach wird der Link aus der Adresszeile
entfernt.

## UwUMail-Seite

JMAP-Capability `urn:uwumail:jmap:uwudocs` mit `UwUDocs/get`, `UwUDocs/set
{code?, url?, autoReceipts?, disconnect?}` und `UwUDocs/send {emailId, blobId?}`; Beschreibung im
UwUMail-Server unter `docs/jmap-uwudocs.md`.

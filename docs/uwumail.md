# UwUMail → UwUDocs

UwUMail legt Mails und Anhänge in UwUDocs ab, ohne dort etwas lesen zu können.
Die UwUDocs-Seite ist fertig (PR #17). Das Protokoll ist der bestehende Eingang (`/api/intake`),
es kommt nichts Neues hinzu.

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

1. `IntakeHead` (siehe `crates/uwudocs-core/src/wire.rs`) mit Dateiname, Content-Type und
   `created_at` bauen, `frame(head, bytes)` per HPKE an `intake` versiegeln.
2. Als API-Aufruf `POST /api/intake` mit Header `X-Intake-Token: <token>` durch die versiegelte Tür:
   `RequestHead {method, path, headers, ts}` + Body framen, an `key` versiegeln und an
   `{url}/api/sealed` posten (Content-Length Pflicht).
3. Antwort mit dem exportierten Antwortschlüssel öffnen (`decrypt_chunked`), `ResponseHead`
   prüfen: 2xx heißt angenommen.

Referenz: `crates/uwudocs-core/src/client.rs` (`send_to_inbox`, `call`),
`crates/uwudocs-crypto/src/{lib.rs,transport.rs}` (HPKE X25519-HKDF-SHA256 / HKDF-SHA256 /
ChaCha20-Poly1305, Chunks mit XChaCha20-Poly1305).

Die Datei bleibt versiegelt liegen und wird zum Dokument, sobald sich der Besitzer anmeldet.
Ganze Mails als `message/rfc822` (`.eml`) schicken: UwUDocs liest Von, An, Datum, Betreff und
den Text (HTML als Text) für Erkennung und Suche, die `.eml` bleibt das Dokument.

## UwUMail-Seite

JMAP-Capability `urn:uwumail:jmap:uwudocs` mit `UwUDocs/get`, `UwUDocs/set
{code?, url?, autoReceipts?, disconnect?}` und `UwUDocs/send {emailId, blobId?}`; Beschreibung im
UwUMail-Server unter `docs/jmap-uwudocs.md`.

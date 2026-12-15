# UwUDocs

Selbst gehosteter, Ende-zu-Ende-verschlüsselter Dokumentenserver für Rechnungen,
Arztrechnungen und Arztberichte. Teil der UwUSuite.

Status: Planung. Siehe [docs/plan.md](docs/plan.md).

## Aus Papra umziehen

`uwudocs-papra-import` liest Papras Datenbank und Dokumentordner direkt (nur lesend, Papra muss
nicht laufen) und lädt jedes Dokument mit Name und Datum in dein Konto. Ein zweiter Lauf überspringt,
was schon da ist.

```sh
cargo build --release -p uwudocs-papra-import
UWUDOCS_PASSWORD=… UWUDOCS_PIN=<Server-Schlüssel> target/release/uwudocs-papra-import \
  papra/app-data/db/db.sqlite /pfad/zu/papra-documents https://docs.example.com mini
```

Der Server liest jedes Dokument dabei neu (Text, OCR, Erkennung). Tags, eigene Felder und Notizen aus
Papra werden nicht übernommen.

## Eingangs-Agent (NAS, Scanner)

`uwudocs-agent` beobachtet einen Ordner und schickt jede neue Datei an dein Konto, versiegelt mit
deinem Eingangsschlüssel: Der Server kann sie erst lesen, wenn du angemeldet bist. Der Agent kennt
dein Passwort nicht, nur ein Upload-Token.

```sh
uwudocs-agent pair agent.json https://docs.example.com <konto>   # einmal, fragt das Passwort
uwudocs-agent watch agent.json /pfad/zum/eingang
```

Gesendete Dateien wandern nach `fertig/`, abgelehnte nach `fehler/`. Im Server-Image ist der Agent
enthalten (Beispiel in `compose.yaml`).

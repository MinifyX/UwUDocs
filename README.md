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

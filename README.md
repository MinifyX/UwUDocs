# UwUDocs

Selbst gehosteter, Ende-zu-Ende-verschlüsselter Dokumentenserver für Rechnungen,
Arztrechnungen und Arztberichte. Teil der UwUSuite.

Status: Planung. Siehe [docs/plan.md](docs/plan.md).

## Betrieb mit Docker

```sh
mkdir -p data && sudo chown 10001:10001 data   # der Server läuft als uid 10001
docker compose up -d
docker compose logs uwudocs                    # Einrichtungscode für das erste Konto
```

Davor gehört ein Reverse-Proxy mit TLS, z. B. Caddy:

```
docs.example.com {
	reverse_proxy 127.0.0.1:8080
}
```

`UWUDOCS_TRUSTED_PROXY` nennt die Adressen des Proxys (einzelne Adressen oder CIDR-Bereiche, mit
Komma getrennt; in `compose.yaml` vorbelegt mit den Docker-Netzen `172.16.0.0/12`). Nur von dort wird
`X-Forwarded-For` geglaubt, und zwar der letzte Eintrag, den Caddy selbst anhängt. Fehlt die
Einstellung, teilen sich alle den Proxy als Adresse, und fünf falsche Anmeldungen von irgendwem
sperren alle aus. Ein ungültiger Wert verhindert den Start.
Steht vor Caddy noch ein Proxy (z. B. Cloudflare), setzt `header_up X-Forwarded-For {client_ip}` im
`reverse_proxy`-Block die echte Adresse, die Caddy selbst ermittelt hat.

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
enthalten (Beispiel in `compose.yaml`). Der Agent läuft dort als uid 1000: vorher `mkdir -p agent && sudo chown 1000:1000 agent`.

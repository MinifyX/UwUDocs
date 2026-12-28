> **Archiviert.** UwUDocs wird nicht weiterentwickelt, es gibt keine neuen Versionen und keine Sicherheitsupdates mehr. Der Code bleibt offen, Forks sind willkommen.

# UwUDocs

Selbst gehosteter, Ende-zu-Ende-verschlüsselter Dokumentenserver für Rechnungen,
Arztrechnungen und Arztberichte. Teil der UwUSuite.

Der Plan von damals steht in [docs/plan.md](docs/plan.md).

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

## Updates

Links unten unter „Version“ steht, ob es etwas Neues gibt. Damit der Admin es dort auch installieren kann,
einmal auf dem Server (Docker Compose und systemd) den Helfer einrichten; UwUDocs zeigt den passenden Befehl:

```sh
docker run --rm --entrypoint cat ghcr.io/minifyx/uwudocs-server:latest /usr/local/share/uwudocs-host.sh | sudo bash -s install
```

Er trägt `/var/lib/uwudocs-host/bridge` als `/host` in eine `compose.override.yaml` ein (gibt es schon eine,
nennt er die Zeile) und startet UwUDocs einmal neu. Der Container bekommt weder Root-Rechte noch den
Docker-Socket: Er legt dort nur einen Auftrag ab, und der Helfer versteht nur „hol die neueste offizielle
Version“. Vor jedem Update sichert er die Datenbank und geht zur alten Version zurück, wenn die neue nicht
hochkommt.

- Nachsehen oder entfernen: `sudo /usr/local/lib/uwudocs-host/helper check` bzw. `remove`.
- Der Server fragt höchstens einmal am Tag bei GitHub nach; `UWUDOCS_UPDATE_CHECK=0` schaltet das ab.
- Ohne Helfer: `docker compose pull && docker compose up -d`.

## Sicherheit und Backup

Alles liegt verschlüsselt im Datenverzeichnis, mit einem Datenschlüssel je Konto. Den Schlüssel
entsperren dein Passwort, dein ausgedruckter Wiederherstellungsschlüssel und der Speicherschlüssel des
Servers (`storage-key`, beim ersten Start erzeugt, nur für den Server lesbar). Mit dem Speicherschlüssel
laufen Eingang, Erkennung und das Ablegen aus UwUMail auch ohne Anmeldung. Bestehende Konten sind ab
ihrer nächsten Anmeldung dabei.

- Wer Datenbank **und** `storage-key` hat, kann alles lesen. `storage-key` getrennt von der Datenbank
  sichern (z. B. im Passwortmanager), nicht im selben Backup. Wer das ganze Datenverzeichnis oder
  Docker-Volume sichert, legt den Schlüssel besser außerhalb ab: `UWUDOCS_STORAGE_KEY_FILE=/run/secrets/uwudocs-storage-key`
  (Pfad frei wählbar, z. B. ein Docker-Secret; ohne die Variable liegt er unter `storage-key` im Datenverzeichnis).
- Agenten (UwUMail, Scanner) können je Konto höchstens 1000 Dateien bzw. 4 GiB in 24 Stunden abgeben;
  darüber versucht der Agent es später noch einmal.
- `server-key` (Transportschlüssel, von den Apps gepinnt) gehört ebenfalls ins Backup.
- Fehlt `storage-key`, startet der Server nicht und ändert nichts: aus dem Backup zurücklegen. Ist er
  endgültig weg, einmal mit `UWUDOCS_NEW_STORAGE_KEY=1` starten. Dokumente gehen nicht verloren,
  Eingang und Erkennung warten dann bis zur nächsten Anmeldung jeder Person.

## Medizinische Dateien

- **DICOM** (CT, MRT, Röntgen, Ultraschall): einzelne Datei oder die ZIP der Patienten-CD, bis 100 MB. Gespeichert
  wird das Original, angezeigt eine PDF daraus (ein Bild je Seite, JPEG, 8 Bit). Zum Befunden taugt nur das Original.
- **CDA** (Arztbriefe als XML) und **FHIR** (JSON oder XML): als Text lesbar und durchsuchbar. Eingebettete
  Dateien, etwa eine PDF im Arztbrief, zeigt UwUDocs noch nicht einzeln an; sie bleiben im Original.

Solche Dateien gehen nie nach Immich.

## Import aus Immich und NAS-Ordnern

Unter „Verbindungen“ sucht UwUDocs in Immich nach Fotos und Bildschirmfotos von Papieren (Smart-Suche
plus Dateinamen) und liest nur diese. Sichere werden Dokumente, das Foto kommt in den Immich-Papierkorb;
unsichere warten als Vorschlag im Eingang. Das läuft nur, solange du angemeldet bist (beim Anmelden
und alle 15 Minuten), die ganze Bibliothek auf Knopfdruck. Der API-Schlüssel braucht dafür zusätzlich
`asset.read`, `asset.view`, `asset.download` und `asset.delete` (Immich ab 1.106).

NAS-Ordner kommen über `UWUDOCS_IMPORT_FOLDERS` dazu: Pfade im Container, mit `:` getrennt,
`konto=/pfad` für ein bestimmtes Konto (ohne Namen gehört der Ordner dem ersten Konto). Gelesen werden
JPEG und PNG in allen Unterordnern außer `@eaDir`, `#recycle` und Punktordnern; Links werden nicht
verfolgt. Übernommene Dateien verschiebt UwUDocs nach `<ordner>/#recycle/UwUDocs/` (Synology-Papierkorb),
der Ordner muss also für uid 10001 schreibbar eingehängt sein.

Umgekehrt gehen gescannte Fotos nach Immich, von selbst aber nur farbige mit klarem Gesicht. CT-, Röntgen-
und andere Bilder bleiben in UwUDocs, bis du sie im Eingang mit „Nach Immich“ freigibst. Die Erkennung ist
nicht unfehlbar: Ein farbiges medizinisches Foto mit Gesicht kann als Alltagsfoto gelten, wenn nichts auf
dem Scan oder im Dateinamen darauf hinweist.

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
deinem Eingangsschlüssel. Der Server übernimmt und liest sie sofort, auch wenn du nicht angemeldet
bist. Der Agent kennt dein Passwort nicht, nur ein Upload-Token.

```sh
uwudocs-agent pair agent.json https://docs.example.com <konto>   # einmal, fragt das Passwort
uwudocs-agent watch agent.json /pfad/zum/eingang
```

Gesendet wird eine Datei erst, wenn sie fertig geschrieben ist: Sie muss 30 Sekunden ruhen, und bei
PDF, JPEG, PNG und Office muss das Dateiende da sein. Fehlt es nach einer Stunde immer noch, gilt sie
als beschädigt und geht so raus. Andere Typen müssen 5 Minuten ruhen. Leere Dateien werden nie
gesendet und bleiben liegen. Ändert sich eine Datei nach dem Senden noch (24 Stunden lang, solange
der Agent läuft), kommt sie noch einmal.

Gesendete Dateien wandern nach `fertig/`, abgelehnte nach `fehler/`. Im Server-Image ist der Agent
enthalten (Beispiel in `compose.yaml`). Der Agent läuft dort als uid 1000: vorher `mkdir -p agent && sudo chown 1000:1000 agent`.

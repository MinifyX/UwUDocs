# UwUDocs für iOS und Android

Native App in Rust mit [Slint](https://slint.dev), im Look von UwUSuite Design 2.1. Sie nutzt
denselben Client-Kern wie die Desktop-App (`crates/uwudocs-core`): versiegelte API (HPKE), beim
ersten Kontakt gepinnter Server-Schlüssel, Konto, Anmelden, Wiederherstellen.

Was die App kann:

- Mit dem Server verbinden (Schlüssel wird gepinnt; ändert er sich, warnt die App und fragt nach).
- Erstes Konto einrichten (mit dem Einmal-Code aus dem Server-Log), anmelden, mit dem
  Wiederherstellungsschlüssel ein neues Passwort setzen.
- Dokumente auflisten, durchsuchen, öffnen (iOS: Quick Look, Android: System-Viewer) und löschen.
- Dokumente scannen: iOS über die VisionKit-Dokumentkamera (Seiten werden in Rust zu einem PDF),
  Android über den ML Kit Document Scanner (liefert direkt ein PDF).
- Dateien hochladen (iOS: Dateien-App, Android: Systemauswahl), höchstens 100 MB.

Passwort und Sitzung werden nie gespeichert; gemerkt werden nur Server-Adresse, Server-Schlüssel und
Name (`settings.json` im App-Datenordner).

## Aufbau

- Eigener Cargo-Workspace (`apps/mobile/Cargo.toml`), damit Server-Image und Server-CI kein Slint
  bauen. Slint 1.19 kommt per `[patch.crates-io]` aus dem Branch `vendor/slint-1.19-a11y` von
  UwUMail-Client (TalkBack-Unterstützung).
- `ui/`: Slint-Oberfläche und die Design-Komponenten. `src/lib.rs`: Zustand und Server-Aufrufe
  (im Hintergrund-Thread). `src/platform/`: Kamera, Dateiauswahl, Öffnen je Plattform (`ios.rs`,
  `android.rs`, `desktop.rs` zum Ausprobieren).
- `android/`: Gradle-Projekt (NativeActivity, ML Kit, FileProvider). `ios/Info.plist`: App-Bündel
  ohne Xcode-Projekt.

## Bauen

Auf dem Desktop ausprobieren (ohne Kamera; Datei per `UWUDOCS_PICK=/pfad/datei.pdf`):

```bash
cargo run
```

Prüfen wie in CI:

```bash
cargo fmt --all --check && cargo clippy --all-targets --locked -- -D warnings && cargo test --locked
```

iOS (Simulator bzw. Gerät; für das Gerät `UWUDOCS_PROFILE` auf ein Provisioning-Profil für
`app.uwudocs` setzen):

```bash
scripts/ios-app.sh simulator
```

```bash
xcrun simctl install booted target/ios-app/simulator/UwUDocs.app && xcrun simctl launch booted app.uwudocs
```

Android (braucht `ANDROID_HOME` mit NDK 30+ und ein JDK 17+; die APK landet in
`android/app/build/outputs/apk/`):

```bash
scripts/android.sh debug
```

Gegen einen lokalen Server im Emulator: `adb reverse tcp:8080 tcp:8080`, dann in der App
`http://127.0.0.1:8080` eintragen. Auch über HTTP bleibt der Inhalt versiegelt; im Betrieb
trotzdem HTTPS nehmen.

## Offen

- Scannen auf einem echten iPhone ist noch nicht getestet (der Simulator hat keine Dokumentkamera).
- Sitzung wird nicht gespeichert: nach jedem Start erneut anmelden.
- Lokale Erinnerungen (M5) fehlen noch.

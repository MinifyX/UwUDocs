//! The one window: connect to a server, set up / log in / recover, then the document list with
//! upload (button or drop), open, save as and delete. Network work runs off the UI thread.

use std::path::{Path, PathBuf};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{prelude::*, *};
use uwu_gpui::tokens::size;
use uwu_gpui::{Button, Icon, NyuEmpty, NyuScene, UwuThemeExt as _};
use uwudocs_core::{Client, Document, Error};
use zeroize::Zeroizing;

use crate::config::{self, Config};

/// As the server's upload limit.
const MAX_UPLOAD: u64 = 100 * 1024 * 1024;
const MIN_PASSWORD: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Connect,
    Login,
    Setup,
    Recover,
    /// Right after setup: the recovery key, shown once.
    RecoveryKey,
    Documents,
}

pub struct Docs {
    config: Config,
    client: Option<Client>,
    screen: Screen,
    url: Entity<InputState>,
    name: Entity<InputState>,
    password: Entity<InputState>,
    password2: Entity<InputState>,
    setup_code: Entity<InputState>,
    recovery: Entity<InputState>,
    filter: Entity<InputState>,
    shown_recovery: Option<Zeroizing<String>>,
    documents: Vec<Document>,
    /// The document whose delete button was pressed once.
    confirm_delete: Option<String>,
    busy: Option<SharedString>,
    /// (text, is an error)
    message: Option<(SharedString, bool)>,
    key_changed: bool,
    _subscriptions: Vec<Subscription>,
}

impl Docs {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let config = Config::load();
        let input = |placeholder: &str, masked: bool, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_owned();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).masked(masked))
        };
        let url = input("https://docs.example.com", false, window, cx);
        let name = input("Name", false, window, cx);
        let password = input("Passwort", true, window, cx);
        let password2 = input("Passwort wiederholen", true, window, cx);
        let setup_code = input("Code aus dem Server-Log", false, window, cx);
        let recovery = input("Wiederherstellungsschlüssel", false, window, cx);
        let filter = input("Suchen …", false, window, cx);

        let mut subscriptions = Vec::new();
        for field in [&url, &name, &password, &password2, &setup_code, &recovery] {
            subscriptions.push(cx.subscribe_in(field, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit(window, cx);
                }
            }));
        }
        subscriptions.push(cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        }));

        let known = !config.server_url.is_empty();
        let (server_url, last_name) = (config.server_url.clone(), config.name.clone());
        url.update(cx, |i, cx| i.set_value(server_url, window, cx));
        name.update(cx, |i, cx| i.set_value(last_name, window, cx));
        let mut this = Self {
            config,
            client: None,
            screen: Screen::Connect,
            url,
            name,
            password,
            password2,
            setup_code,
            recovery,
            filter,
            shown_recovery: None,
            documents: Vec::new(),
            confirm_delete: None,
            busy: None,
            message: None,
            key_changed: false,
            _subscriptions: subscriptions,
        };
        if known {
            this.connect(window, cx);
        }
        this
    }

    // ---- running work off the UI thread -------------------------------------------------------

    fn run<T: Send + 'static>(
        &mut self,
        busy: &str,
        work: impl FnOnce() -> Result<T, Error> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(SharedString::from(busy.to_owned()));
        self.message = None;
        cx.notify();
        let task = cx.background_spawn(async move { work() });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match result {
                    Ok(value) => done(this, value, window, cx),
                    Err(error) => this.fail(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn fail(&mut self, error: Error) {
        match error {
            Error::KeyChanged => {
                self.key_changed = true;
                self.screen = Screen::Connect;
            }
            Error::Unauthorized if self.screen == Screen::Documents => {
                self.screen = Screen::Login;
                self.documents.clear();
                self.say("Die Sitzung ist abgelaufen. Bitte melde dich neu an.", true);
            }
            error => self.say(error.to_string(), true),
        }
    }

    fn say(&mut self, text: impl Into<SharedString>, error: bool) {
        self.message = Some((text.into(), error));
    }

    fn value(input: &Entity<InputState>, cx: &App) -> String {
        input.read(cx).value().trim().to_owned()
    }

    fn secret(input: &Entity<InputState>, cx: &App) -> Zeroizing<String> {
        Zeroizing::new(input.read(cx).value().to_string())
    }

    fn clear(&self, inputs: &[&Entity<InputState>], window: &mut Window, cx: &mut Context<Self>) {
        for input in inputs {
            input.update(cx, |i, cx| i.set_value("", window, cx));
        }
    }

    fn go(&mut self, screen: Screen, cx: &mut Context<Self>) {
        self.screen = screen;
        self.message = None;
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.screen {
            Screen::Connect => self.connect(window, cx),
            Screen::Login => self.login(window, cx),
            Screen::Setup => self.setup(window, cx),
            Screen::Recover => self.recover(window, cx),
            Screen::RecoveryKey | Screen::Documents => {}
        }
    }

    // ---- server and account -------------------------------------------------------------------

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = Self::value(&self.url, cx).trim_end_matches('/').to_owned();
        if url.is_empty() {
            return self.say("Gib die Adresse deines UwUDocs-Servers ein.", true);
        }
        // The pin belongs to one address; another address is a new server.
        let pinned = (url == self.config.server_url && !self.config.server_key.is_empty())
            .then(|| self.config.server_key.clone());
        self.run(
            "Verbinde …",
            move || Client::connect(&url, pinned.as_deref()),
            |this, client, _, cx| {
                this.config.server_url = client.base_url().to_owned();
                this.config.server_key = client.server_key();
                this.config.save();
                this.client = Some(client);
                this.key_changed = false;
                this.go(Screen::Login, cx);
            },
            window,
            cx,
        );
    }

    /// Only after the person said the server was set up anew.
    fn trust_new_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.config.server_key.clear();
        self.config.save();
        self.key_changed = false;
        self.connect(window, cx);
    }

    fn login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else { return self.go(Screen::Connect, cx) };
        let (name, password) = (Self::value(&self.name, cx), Self::secret(&self.password, cx));
        if name.is_empty() || password.is_empty() {
            return self.say("Name und Passwort fehlen.", true);
        }
        let n = name.clone();
        self.run(
            "Melde an …",
            move || {
                client.login(&n, &password)?;
                client.documents()
            },
            move |this, documents, window, cx| {
                this.config.name = name;
                this.config.save();
                this.clear(&[&this.password], window, cx);
                this.documents = documents;
                this.go(Screen::Documents, cx);
            },
            window,
            cx,
        );
    }

    fn setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else { return self.go(Screen::Connect, cx) };
        let (name, code) = (Self::value(&self.name, cx), Self::value(&self.setup_code, cx));
        let (password, again) = (Self::secret(&self.password, cx), Self::secret(&self.password2, cx));
        if name.is_empty() || code.is_empty() {
            return self.say("Name und Einrichtungscode fehlen.", true);
        }
        if password.chars().count() < MIN_PASSWORD {
            return self.say("Das Passwort braucht mindestens 12 Zeichen.", true);
        }
        if *password != *again {
            return self.say("Die Passwörter sind nicht gleich.", true);
        }
        let n = name.clone();
        self.run(
            "Richte das Konto ein …",
            move || {
                let recovery = client.setup(&n, &password, &code)?;
                client.login(&n, &password)?;
                Ok(recovery)
            },
            move |this, recovery, window, cx| {
                this.config.name = name;
                this.config.save();
                this.clear(&[&this.password, &this.password2, &this.setup_code], window, cx);
                this.shown_recovery = Some(recovery);
                this.go(Screen::RecoveryKey, cx);
            },
            window,
            cx,
        );
    }

    fn recover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else { return self.go(Screen::Connect, cx) };
        let (name, key) = (Self::value(&self.name, cx), Self::secret(&self.recovery, cx));
        let (password, again) = (Self::secret(&self.password, cx), Self::secret(&self.password2, cx));
        if name.is_empty() || key.trim().is_empty() {
            return self.say("Name und Wiederherstellungsschlüssel fehlen.", true);
        }
        if password.chars().count() < MIN_PASSWORD {
            return self.say("Das neue Passwort braucht mindestens 12 Zeichen.", true);
        }
        if *password != *again {
            return self.say("Die Passwörter sind nicht gleich.", true);
        }
        self.run(
            "Setze das Passwort neu …",
            move || {
                client.recover(&name, key.trim(), &password)?;
                client.documents()
            },
            |this, documents, window, cx| {
                this.clear(&[&this.password, &this.password2, &this.recovery], window, cx);
                this.documents = documents;
                this.go(Screen::Documents, cx);
                this.say("Neues Passwort gesetzt.", false);
            },
            window,
            cx,
        );
    }

    fn logout(&mut self, cx: &mut Context<Self>) {
        if let Some(client) = self.client.clone() {
            // Ends here at once; the server is told in the background.
            cx.background_spawn(async move { client.logout() }).detach();
        }
        self.documents.clear();
        self.confirm_delete = None;
        config::clear_open_dir();
        self.go(Screen::Login, cx);
    }

    // ---- documents ----------------------------------------------------------------------------

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else { return };
        self.run("Lade …", move || client.documents(), |this, docs, _, _| this.documents = docs, window, cx);
    }

    fn pick_upload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Hochladen".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                this.update_in(cx, |this, window, cx| this.upload(paths, window, cx)).ok();
            }
        })
        .detach();
    }

    fn upload(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else { return };
        if self.screen != Screen::Documents || paths.is_empty() {
            return;
        }
        let count = paths.len();
        self.run(
            &format!("Lade {count} Datei(en) hoch …"),
            move || {
                for path in &paths {
                    let name = file_name(path);
                    let too_big = std::fs::metadata(path).map(|m| !m.is_file() || m.len() > MAX_UPLOAD);
                    if too_big.unwrap_or(true) {
                        return Err(Error::Server {
                            status: 413,
                            message: format!("{name}: kein Dokument oder größer als 100 MB"),
                        });
                    }
                    let bytes =
                        Zeroizing::new(std::fs::read(path).map_err(|e| Error::Network(format!("{name}: {e}")))?);
                    client.upload(&name, config::content_type(&name), &bytes)?;
                }
                client.documents()
            },
            move |this, docs, _, _| {
                this.documents = docs;
                this.say(format!("{count} Datei(en) verschlüsselt hochgeladen."), false);
            },
            window,
            cx,
        );
    }

    /// Writes the document into the private open folder and hands it to the system viewer.
    fn open(&mut self, doc: Document, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else { return };
        let Some(dir) = config::open_dir() else { return };
        self.run(
            "Öffne …",
            move || {
                let bytes = client.download(&doc.id)?;
                let path = dir.join(&doc.id[..12.min(doc.id.len())]).join(file_name(Path::new(&doc.filename)));
                write_private(&path, &bytes).map_err(|e| Error::Network(e.to_string()))?;
                Ok(path)
            },
            |_, path, _, cx| cx.open_with_system(&path),
            window,
            cx,
        );
    }

    fn save_as(&mut self, doc: Document, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else { return };
        let start = dirs::document_dir().or_else(dirs::home_dir).unwrap_or_default();
        let picked = cx.prompt_for_new_path(&start, Some(&file_name(Path::new(&doc.filename))));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(target))) = picked.await else { return };
            this.update_in(cx, |this, window, cx| {
                this.run(
                    "Speichere …",
                    move || {
                        let bytes = client.download(&doc.id)?;
                        std::fs::write(&target, &*bytes).map_err(|e| Error::Network(e.to_string()))?;
                        Ok(target)
                    },
                    |this, target, _, _| this.say(format!("Gespeichert: {}", target.display()), false),
                    window,
                    cx,
                )
            })
            .ok();
        })
        .detach();
    }

    fn delete(&mut self, doc: Document, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm_delete.as_deref() != Some(&doc.id) {
            self.confirm_delete = Some(doc.id);
            return cx.notify();
        }
        self.confirm_delete = None;
        let Some(client) = self.client.clone() else { return };
        self.run(
            "Lösche …",
            move || {
                client.delete(&doc.id)?;
                client.documents()
            },
            |this, docs, _, _| this.documents = docs,
            window,
            cx,
        );
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Dokument".into())
}

/// Readable only by this user: the file is decrypted.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().expect("joined under the open folder");
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)?;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    std::io::Write::write_all(&mut opts.open(path)?, bytes)
}

fn icon_for(content_type: &str) -> Icon {
    match content_type {
        t if t.starts_with("image/") => Icon::ImageFile,
        "message/rfc822" => Icon::Mail,
        _ => Icon::Document,
    }
}

// ---- drawing ------------------------------------------------------------------------------------

impl Docs {
    fn field(label: &'static str, input: &Entity<InputState>, cx: &App) -> Div {
        let c = cx.uwu().colors;
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(size::TEXT_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.muted)
                    .child(label),
            )
            .child(Input::new(input))
    }

    fn form(&self, title: &'static str, text: &'static str, cx: &App) -> Div {
        let c = cx.uwu().colors;
        div()
            .w(px(400.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(28.))
            .rounded(px(size::RADIUS_CARD))
            .bg(c.surface)
            .border_1()
            .border_color(c.hairline)
            .child(div().text_size(px(size::TEXT_TITLE)).font_weight(FontWeight::BOLD).child(title))
            .child(div().text_color(c.muted).child(text))
    }

    fn render_account(&mut self, cx: &mut Context<Self>) -> Div {
        let c = cx.uwu().colors;
        let busy = self.busy.is_some();
        let card = match self.screen {
            Screen::Connect => {
                let card = self
                    .form("UwUDocs", "Deine Dokumente, verschlüsselt auf deinem eigenen Server.", cx)
                    .child(Self::field("Server-Adresse", &self.url, cx))
                    .child(
                        Button::new("connect")
                            .primary()
                            .icon(Icon::Connect)
                            .label("Verbinden")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))),
                    );
                if self.key_changed {
                    card.child(div().text_color(c.danger_ink).child(Error::KeyChanged.to_string())).child(
                        Button::new("trust")
                            .danger()
                            .label("Server wurde neu aufgesetzt: neuem Schlüssel vertrauen")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| this.trust_new_key(window, cx))),
                    )
                } else {
                    card
                }
            }
            Screen::Login => self
                .form("Anmelden", "Mit deinem UwUDocs-Konto.", cx)
                .child(Self::field("Name", &self.name, cx))
                .child(Self::field("Passwort", &self.password, cx))
                .child(
                    Button::new("login")
                        .primary()
                        .icon(Icon::SignIn)
                        .label("Anmelden")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| this.login(window, cx))),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(4.))
                        .child(
                            Button::new("to-recover")
                                .ghost()
                                .label("Passwort vergessen?")
                                .on_click(cx.listener(|this, _, _, cx| this.go(Screen::Recover, cx))),
                        )
                        .child(
                            Button::new("to-setup")
                                .ghost()
                                .label("Erstes Konto einrichten")
                                .on_click(cx.listener(|this, _, _, cx| this.go(Screen::Setup, cx))),
                        )
                        .child(
                            Button::new("to-connect")
                                .ghost()
                                .label("Anderer Server")
                                .on_click(cx.listener(|this, _, _, cx| this.go(Screen::Connect, cx))),
                        ),
                ),
            Screen::Setup => self
                .form(
                    "Erstes Konto",
                    "Der Einrichtungscode steht im Log des Servers, solange es noch kein Konto gibt.",
                    cx,
                )
                .child(Self::field("Name", &self.name, cx))
                .child(Self::field("Passwort (mindestens 12 Zeichen)", &self.password, cx))
                .child(Self::field("Passwort wiederholen", &self.password2, cx))
                .child(Self::field("Einrichtungscode", &self.setup_code, cx))
                .child(
                    Button::new("setup")
                        .primary()
                        .icon(Icon::Done)
                        .label("Konto einrichten")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| this.setup(window, cx))),
                )
                .child(
                    Button::new("back")
                        .ghost()
                        .icon(Icon::Back)
                        .label("Zurück")
                        .on_click(cx.listener(|this, _, _, cx| this.go(Screen::Login, cx))),
                ),
            Screen::Recover => self
                .form(
                    "Passwort vergessen",
                    "Mit dem Wiederherstellungsschlüssel von der Einrichtung setzt du ein neues Passwort.",
                    cx,
                )
                .child(Self::field("Name", &self.name, cx))
                .child(Self::field("Wiederherstellungsschlüssel", &self.recovery, cx))
                .child(Self::field("Neues Passwort", &self.password, cx))
                .child(Self::field("Neues Passwort wiederholen", &self.password2, cx))
                .child(
                    Button::new("recover")
                        .primary()
                        .icon(Icon::Restore)
                        .label("Neues Passwort setzen")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| this.recover(window, cx))),
                )
                .child(
                    Button::new("back")
                        .ghost()
                        .icon(Icon::Back)
                        .label("Zurück")
                        .on_click(cx.listener(|this, _, _, cx| this.go(Screen::Login, cx))),
                ),
            Screen::RecoveryKey => {
                let key = self.shown_recovery.as_ref().map(|k| k.to_string()).unwrap_or_default();
                let copy = key.clone();
                self.form(
                    "Dein Wiederherstellungsschlüssel",
                    "Druck ihn aus oder schreib ihn auf und bewahr ihn sicher auf. Er wird nur jetzt angezeigt. \
                     Ohne Passwort und ohne diesen Schlüssel sind deine Dokumente für immer weg, auch für den Admin.",
                    cx,
                )
                .child(
                    div()
                        .p(px(12.))
                        .rounded(px(size::RADIUS_CONTROL))
                        .bg(c.elevated)
                        .font_family(uwu_gpui::MONO)
                        .text_size(px(size::TEXT_READING))
                        .child(key),
                )
                .child(
                    Button::new("copy")
                        .icon(Icon::Copy)
                        .label("Kopieren")
                        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))),
                )
                .child(
                    Button::new("stored").primary().icon(Icon::Done).label("Ich habe ihn sicher aufbewahrt").on_click(
                        cx.listener(|this, _, window, cx| {
                            this.shown_recovery = None;
                            this.go(Screen::Documents, cx);
                            this.refresh(window, cx);
                        }),
                    ),
                )
            }
            Screen::Documents => unreachable!("drawn by render_documents"),
        };
        div().size_full().flex().items_center().justify_center().child(card)
    }

    fn render_documents(&mut self, cx: &mut Context<Self>) -> Div {
        let c = cx.uwu().colors;
        let query = self.filter.read(cx).value().to_lowercase();
        let shown: Vec<Document> = self
            .documents
            .iter()
            .filter(|d| query.is_empty() || d.filename.to_lowercase().contains(&query))
            .cloned()
            .collect();
        let busy = self.busy.is_some();

        let bar = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(24.))
            .py(px(14.))
            .border_b_1()
            .border_color(c.hairline)
            .child(div().text_size(px(size::TEXT_SECTION)).font_weight(FontWeight::BOLD).child("Dokumente"))
            .child(div().text_color(c.muted).child(format!("{}", self.documents.len())))
            .child(div().flex_1())
            .child(div().w(px(240.)).child(Input::new(&self.filter)))
            .child(
                Button::new("upload")
                    .primary()
                    .icon(Icon::Upload)
                    .label("Hochladen")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.pick_upload(window, cx))),
            )
            .child(
                Button::new("refresh")
                    .ghost()
                    .icon(Icon::Refresh)
                    .tooltip("Aktualisieren")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.refresh(window, cx))),
            )
            .child(
                Button::new("logout")
                    .ghost()
                    .icon(Icon::SignOut)
                    .tooltip("Abmelden")
                    .on_click(cx.listener(|this, _, _, cx| this.logout(cx))),
            );

        let body = if self.documents.is_empty() {
            div().flex_1().flex().items_center().justify_center().child(
                div().w(px(340.)).child(
                    NyuEmpty::new(NyuScene::Inbox, "Noch keine Dokumente")
                        .text("Zieh Rechnungen, Arztberichte oder Scans hierher oder lade sie hoch."),
                ),
            )
        } else if shown.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(div().w(px(340.)).child(NyuEmpty::new(NyuScene::NoResults, "Nichts gefunden")))
        } else {
            let rows = shown.into_iter().enumerate().map(|(ix, doc)| {
                let confirm = self.confirm_delete.as_deref() == Some(doc.id.as_str());
                let (d1, d2, d3) = (doc.clone(), doc.clone(), doc.clone());
                div()
                    .id(("doc", ix))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(24.))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(c.hairline)
                    .hover(|s| s.bg(c.accent_tint))
                    .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                        if e.click_count() == 2 {
                            this.open(d1.clone(), window, cx);
                        }
                    }))
                    .child(icon_for(&doc.content_type).el(c.muted))
                    .child(div().flex_1().min_w_0().truncate().child(doc.filename.clone()))
                    .child(div().text_color(c.muted).text_size(px(size::TEXT_META)).child(config::date(doc.created_at)))
                    .child(
                        Button::new(("open", ix))
                            .ghost()
                            .icon(Icon::OpenExternal)
                            .tooltip("Öffnen")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, window, cx| this.open(d2.clone(), window, cx))),
                    )
                    .child(
                        Button::new(("save", ix))
                            .ghost()
                            .icon(Icon::Download)
                            .tooltip("Speichern unter …")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, window, cx| this.save_as(d3.clone(), window, cx))),
                    )
                    .child({
                        let button = Button::new(("delete", ix)).danger().disabled(busy);
                        let button = if confirm {
                            button.icon(Icon::Delete).label("Wirklich löschen?")
                        } else {
                            button.ghost().icon(Icon::Delete).tooltip("Löschen")
                        };
                        button.on_click(cx.listener(move |this, _, window, cx| this.delete(doc.clone(), window, cx)))
                    })
            });
            div().flex_1().child(div().id("list").size_full().overflow_y_scroll().children(rows))
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.upload(paths.paths().to_vec(), window, cx);
            }))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(c.accent_tint))
            .child(bar)
            .child(body)
    }
}

impl Render for Docs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.uwu().colors;
        let main = if self.screen == Screen::Documents { self.render_documents(cx) } else { self.render_account(cx) };
        let status = self.busy.clone().map(|b| (b, c.muted)).or_else(|| {
            self.message.clone().map(|(text, error)| (text, if error { c.danger_ink } else { c.success_ink }))
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(c.canvas)
            .text_color(c.ink)
            .font_family(uwu_gpui::SANS)
            .text_size(px(size::TEXT_BODY))
            .child(div().flex_1().min_h_0().child(main))
            .when_some(status, |el, (text, color)| {
                el.child(
                    div()
                        .px(px(24.))
                        .py(px(8.))
                        .border_t_1()
                        .border_color(c.hairline)
                        .text_size(px(size::TEXT_META))
                        .text_color(color)
                        .child(text),
                )
            })
    }
}

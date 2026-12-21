use uwudocs_server::{AppState, app, data_dir};

fn main() -> anyhow::Result<()> {
    let listen = std::env::var("UWUDOCS_LISTEN").unwrap_or_else(|_| "0.0.0.0:8080".into());
    match std::env::args().nth(1).as_deref() {
        // Docker HEALTHCHECK: distroless has no curl.
        Some("health") => {
            let port = listen.rsplit(':').next().unwrap_or("8080");
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port.parse::<u16>()?))?;
            use std::io::{Read, Write};
            s.write_all(b"GET /healthz HTTP/1.0\r\n\r\n")?;
            let mut out = String::new();
            s.read_to_string(&mut out)?;
            anyhow::ensure!(out.starts_with("HTTP/1.0 200") || out.starts_with("HTTP/1.1 200"), "unhealthy");
            Ok(())
        }
        // PDF changes in a process of their own; see `pdf`.
        Some("pdf") => uwudocs_server::pdf::main(&std::env::args().skip(2).collect::<Vec<_>>()),
        Some("picture") => uwudocs_server::picture::main(&std::env::args().skip(2).collect::<Vec<_>>()),
        Some("dicom") => uwudocs_server::dicom::main(&std::env::args().skip(2).collect::<Vec<_>>()),
        // Reads a file from stdin like the server does and prints what it found per page, without
        // the text: for checking rotation and quality thresholds on real scans.
        Some("inspect") => inspect(),
        None | Some("serve") => serve(&listen),
        Some(other) => anyhow::bail!("unknown command {other:?} (serve, health, pdf, picture, dicom, inspect)"),
    }
}

#[tokio::main]
async fn inspect() -> anyhow::Result<()> {
    use std::io::Read;
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input)?;
    let ex = uwudocs_server::extract::Extractor::default();
    let Some(read) = ex.read(&input).await else { anyhow::bail!("nothing readable") };
    for (i, p) in read.pages.iter().enumerate() {
        println!(
            "Seite {}: {} Zeichen, {} Wörter, OCR {}, Sicherheit {:?}, gedreht {}, {:?}",
            i + 1,
            p.text.chars().count(),
            p.words,
            p.ocr,
            p.confidence.map(|c| c.round()),
            p.turned,
            p.looks
        );
    }
    for (i, p) in read.pages.iter().enumerate().filter(|(_, p)| !p.photos.is_empty()) {
        let sure = p.photos.iter().filter(|f| f.everyday).count();
        println!("Seite {}: {} Fotos, {sure} sicher Alltagsfotos", i + 1, p.photos.len());
    }
    println!(
        "Fotodokument {:?}",
        uwudocs_server::immich::photo_document(&read.pages, "").map(|p| (p.pages, p.count, p.date))
    );
    // What enhancing would give (lighter, streaks wiped out), without the text.
    for (i, p) in read.pages.iter().enumerate().filter(|(_, p)| p.ocr) {
        let n = u32::try_from(i + 1)?;
        let lighten = !uwudocs_server::extract::issues(p).is_empty();
        match ex.enhance_page(&input, n, lighten).await {
            Some((_, w, h, page, streaks)) => println!(
                "Seite {n} aufgebessert ({w}×{h}, {streaks} Streifen): Sicherheit {:?} → {:?}, {:?}",
                p.confidence.map(|c| c.round()),
                page.confidence.map(|c| c.round()),
                uwudocs_server::extract::issues(&page)
            ),
            None if lighten => println!("Seite {n}: Aufbessern gescheitert"),
            None => {}
        }
    }
    let texts: Vec<&str> = read.pages.iter().map(|p| p.text.as_str()).collect();
    // Page numbers from 1; "?" marks a cut that is only suggested.
    let cuts: Vec<String> = uwudocs_recognize::pages::cuts(&texts)
        .iter()
        .map(|&(i, sure)| format!("{}{}", i + 1, if sure { "" } else { "?" }))
        .collect();
    println!("Schnitte {cuts:?}");
    println!("Qualität {:?}", uwudocs_server::extract::quality(&read.pages));
    Ok(())
}

#[tokio::main]
async fn serve(listen: &str) -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let state = AppState::open(&data_dir())?;
    uwudocs_server::accounts::resume_all(&state).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let no_users: bool =
        state.db.lock().expect("db lock").query_row("SELECT NOT EXISTS(SELECT 1 FROM users)", [], |r| r.get(0))?;
    if no_users {
        tracing::warn!("no account yet: create the first one with setup code {}", state.setup_code);
    }
    let listener = tokio::net::TcpListener::bind(listen).await?;
    tracing::info!("listening on {listen}");
    axum::serve(listener, app(state).into_make_service_with_connect_info::<std::net::SocketAddr>())
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

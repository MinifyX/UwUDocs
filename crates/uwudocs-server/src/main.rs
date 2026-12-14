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
        None | Some("serve") => serve(&listen),
        Some(other) => anyhow::bail!("unknown command {other:?} (serve, health)"),
    }
}

#[tokio::main]
async fn serve(listen: &str) -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let state = AppState::open(&data_dir())?;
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

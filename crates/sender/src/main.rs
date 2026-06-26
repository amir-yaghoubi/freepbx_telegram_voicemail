mod audio;
mod config;
mod server;
mod telegram;

use axum_server::tls_rustls::RustlsConfig;
use clap::Parser;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser)]
#[command(name = "freepbx-tg-sender")]
struct Cli {
    #[arg(long, default_value = "/etc/freepbx-tg/sender.toml")]
    config: PathBuf,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // rustls 0.23 requires a process-level CryptoProvider when more than one
    // provider is compiled in.  The tls-rustls feature enables aws-lc-rs; install
    // it explicitly so the call is idempotent even if the crate ever changes.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();

    let cli = Cli::parse();
    let cfg = config::load(&cli.config)?;

    let tg = telegram::Telegram::new(&cfg.telegram.bot_token, cfg.telegram.proxy.as_deref())?;
    let state = Arc::new(server::AppState {
        token: cfg.server.token.clone(),
        routing: cfg.telegram.routing,
        ffmpeg_path: cfg.audio.ffmpeg_path.clone(),
        telegram: Arc::new(tg),
    });
    let app = server::router(state);

    let addr: SocketAddr = cfg.server.bind.parse()?;
    let tls = RustlsConfig::from_pem_file(&cfg.server.tls_cert, &cfg.server.tls_key).await?;
    tracing::info!(%addr, "sender listening (TLS)");
    axum_server::bind_rustls(addr, tls)
        .serve(app.into_make_service())
        .await?;
    Ok(())
}

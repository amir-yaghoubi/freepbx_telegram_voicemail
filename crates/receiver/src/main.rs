mod client;
mod config;
mod email;
mod spool;

use clap::Parser;
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "freepbx-tg-receiver")]
struct Cli {
    #[arg(long, default_value = "/etc/freepbx-tg/receiver.toml")]
    config: PathBuf,
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    let cfg = match config::load(&cli.config) {
        Ok(c) => c,
        Err(e) => {
            tracing::error!(error = %e, "failed to load config");
            return ExitCode::FAILURE;
        }
    };
    let http = match client::build(&cfg.sender) {
        Ok(c) => c,
        Err(e) => {
            tracing::error!(error = %e, "failed to build http client");
            return ExitCode::FAILURE;
        }
    };

    let spool_dir = std::path::Path::new(&cfg.retry.spool_dir);
    drain_spool(&http, &cfg, spool_dir);

    let mut raw = Vec::new();
    if let Err(e) = std::io::stdin().read_to_end(&mut raw) {
        tracing::error!(error = %e, "failed to read stdin");
        return ExitCode::FAILURE;
    }

    let payload = match email::parse_email(&raw) {
        Ok(p) => p,
        Err(e) => {
            tracing::error!(error = %e, "could not parse email");
            return ExitCode::FAILURE; // Postfix records the failure
        }
    };

    if !client::send_with_retry(&http, &cfg.sender, &cfg.retry, &payload) {
        match spool::write(spool_dir, &payload) {
            Ok(p) => tracing::warn!(path = %p.display(), "sender unreachable; spooled payload"),
            Err(e) => tracing::error!(error = %e, "failed to spool payload after send failure"),
        }
    }
    ExitCode::SUCCESS
}

fn drain_spool(
    http: &reqwest::blocking::Client,
    cfg: &config::ReceiverConfig,
    dir: &std::path::Path,
) {
    for path in spool::list(dir) {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(payload) = serde_json::from_slice::<common::Payload>(&bytes) else {
            tracing::warn!(path = %path.display(), "removing unreadable spool file");
            let _ = spool::remove(&path);
            continue;
        };
        if client::send_with_retry(http, &cfg.sender, &cfg.retry, &payload) {
            let _ = spool::remove(&path);
            tracing::info!(path = %path.display(), "drained spooled payload");
        }
    }
}

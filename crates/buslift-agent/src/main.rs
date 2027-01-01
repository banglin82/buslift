//! `buslift-agent` — long-running **passive** MIL-STD-1553C capture daemon.
//!
//! The agent reads from a configured passive adapter, reconstructs and
//! validates messages, and offloads normalized events to a sink. It supports a
//! TOML config file, structured JSON logging, graceful shutdown on
//! SIGINT/SIGTERM, and a metrics snapshot. Prometheus and OpenTelemetry export
//! are scaffolded behind the `metrics`/`otel` features.
//!
//! The agent never transmits onto a bus. See `docs/safety.md`.

mod config;
mod flight;
mod metrics;
mod output;
mod run;
mod udp;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use config::Config;
use metrics::Metrics;

fn print_usage() {
    eprintln!(
        "buslift-agent — passive MIL-STD-1553C capture daemon\n\n\
         USAGE:\n  buslift-agent [CONFIG.toml] [--check]\n\n\
         If CONFIG.toml is omitted, built-in defaults are used (mock adapter,\n\
         jsonl sink). --check validates the config and exits."
    );
}

fn load_config(path: Option<&str>) -> anyhow::Result<Config> {
    match path {
        Some(p) => {
            let text = std::fs::read_to_string(p)
                .map_err(|e| anyhow::anyhow!("reading config {p}: {e}"))?;
            Config::from_toml(&text)
        }
        None => Ok(Config::default()),
    }
}

fn init_logging(format: &str) {
    let builder = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr);
    if format == "json" {
        builder.json().init();
    } else {
        builder.init();
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print_usage();
        return Ok(());
    }
    let check_only = args.iter().any(|a| a == "--check");
    let config_path = args
        .iter()
        .find(|a| !a.starts_with("--"))
        .map(String::as_str);

    let config = load_config(config_path)?;
    init_logging(&config.observability.log_format);

    if check_only {
        run::validate_config(&config)?;
        tracing::info!("config OK");
        println!("{}", toml::to_string_pretty(&config)?);
        return Ok(());
    }

    let metrics = Arc::new(Metrics::default());
    let shutdown = Arc::new(AtomicBool::new(false));

    // Graceful shutdown: set the flag on SIGINT/SIGTERM.
    let signal_shutdown = shutdown.clone();
    tokio::spawn(async move {
        wait_for_shutdown().await;
        tracing::info!("signal received; requesting shutdown");
        signal_shutdown.store(true, Ordering::Relaxed);
    });

    run::run(config, metrics, shutdown).await
}

/// Await SIGINT (Ctrl-C) or, on Unix, SIGTERM.
async fn wait_for_shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let Ok(mut sigterm) = signal(SignalKind::terminate()) else {
            let _ = tokio::signal::ctrl_c().await;
            return;
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = sigterm.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

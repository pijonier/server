// SPDX-FileCopyrightText: 2026 Pijonier contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use pijonier::api::{self, AppState};
use pijonier::docker::DockerHandle;
use pijonier::socket;
use tracing_subscriber::EnvFilter;

/// The Pijonier server: drives the dev containers of this host for the apps and `pij`.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve the API on a Unix socket, until stopped.
    Serve {
        /// The socket to listen on [default: $XDG_RUNTIME_DIR/pijonier/server.sock]
        #[arg(long, env = "PIJONIER_SOCKET")]
        socket: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        .init();
    match Cli::parse().command {
        Command::Serve { socket } => serve(socket).await,
    }
}

async fn serve(socket_path: Option<PathBuf>) -> Result<()> {
    let socket_path = socket_path.or_else(socket::default_path).context(
        "XDG_RUNTIME_DIR is not set: give the socket's path with --socket or PIJONIER_SOCKET",
    )?;
    let listener = socket::bind(&socket_path).await?;
    tracing::info!(socket = %socket_path.display(), "listening");
    let docker = DockerHandle::local_defaults();
    if let Err(error) = docker.get().await {
        tracing::warn!(%error, "the Docker Engine did not answer; projects are unavailable until it does");
    }

    let served = axum::serve(listener, api::router(AppState { docker }))
        .with_graceful_shutdown(shutdown_signal())
        .await;
    // Left behind, the socket would only be replaced at the next start.
    let _ = std::fs::remove_file(&socket_path);
    served.context("serving the API")?;
    tracing::info!("stopped");
    Ok(())
}

async fn shutdown_signal() {
    let interrupt = tokio::signal::ctrl_c();
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("installing the SIGTERM handler");
    tokio::select! {
        _ = interrupt => {}
        _ = terminate.recv() => {}
    }
}

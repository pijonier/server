// SPDX-FileCopyrightText: 2026 Pijonier contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use pijonier::api::{self, AppState};
use pijonier::engine::Engine;
use pijonier::socket;
use pijonier::store::{self, Store};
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
        /// The API socket of Pijonier's own rootless container engine, such as
        /// $XDG_RUNTIME_DIR/podman/podman.sock (Podman) or $XDG_RUNTIME_DIR/docker.sock
        /// (Docker rootless). An engine that runs as root is refused.
        #[arg(long, env = "PIJONIER_ENGINE_SOCKET")]
        engine_socket: PathBuf,
        /// The state file [default: $XDG_STATE_HOME/pijonier/state.sqlite]
        #[arg(long, env = "PIJONIER_STATE")]
        state: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        .init();
    match Cli::parse().command {
        Command::Serve {
            socket,
            engine_socket,
            state,
        } => serve(socket, engine_socket, state).await,
    }
}

async fn serve(
    socket_path: Option<PathBuf>,
    engine_socket: PathBuf,
    state_path: Option<PathBuf>,
) -> Result<()> {
    let socket_path = socket_path.or_else(socket::default_path).context(
        "XDG_RUNTIME_DIR is not set: give the socket's path with --socket or PIJONIER_SOCKET",
    )?;
    let state_path = state_path
        .or_else(store::default_path)
        .context("HOME is not set: give the state file's path with --state or PIJONIER_STATE")?;
    let store = Store::open(&state_path)
        .with_context(|| format!("opening the state file {}", state_path.display()))?;
    let listener = socket::bind(&socket_path).await?;
    tracing::info!(socket = %socket_path.display(), state = %state_path.display(), "listening");
    let engine = Engine::new(engine_socket);
    if let Err(error) = engine.get().await {
        tracing::warn!(%error, "containers are unknown until the engine answers");
    }

    let served = axum::serve(listener, api::router(AppState { engine, store }))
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

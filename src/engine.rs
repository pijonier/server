// SPDX-FileCopyrightText: 2026 Pijonier contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The container engine that holds the projects' containers.
//!
//! It is Pijonier's own engine, rootless, that holds nothing but the projects' containers:
//! Docker rootless or Podman, both reached through the Docker Engine API on a Unix socket. The
//! server never drives an engine that runs as root, such as the host's own Docker, so it can
//! neither touch the other containers of the host nor act as root through it.
//!
//! The engine may not be up when the server starts, and may restart while it runs: the
//! connection is made at the first request that needs it, and tried again at the next request
//! for as long as it fails.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use bollard::{API_DEFAULT_VERSION, Docker};
use tokio::sync::Mutex;

/// The security option a rootless engine reports in its `/info`.
const ROOTLESS_OPTION: &str = "name=rootless";

/// How long a request to the engine may take, in seconds.
const TIMEOUT_SECS: u64 = 120;

/// Why the engine cannot be used.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("the container engine at {path} did not answer: {source}")]
    Unreachable {
        path: PathBuf,
        source: bollard::errors::Error,
    },
    #[error(
        "the container engine at {0} runs as root; Pijonier only drives a rootless engine of its own"
    )]
    NotRootless(PathBuf),
}

/// Where the engine is, and the connection to it once made.
#[derive(Clone)]
pub struct Engine {
    socket: PathBuf,
    connected: Arc<Mutex<Option<Docker>>>,
}

impl Engine {
    /// The engine listening on the Unix socket at `socket`.
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self {
            socket: socket.into(),
            connected: Arc::new(Mutex::new(None)),
        }
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// The client of the engine, connecting first when needed.
    ///
    /// At the first connection, the API version is negotiated, so that an older engine is
    /// spoken to in a version it knows, and the engine is checked to be rootless.
    pub async fn get(&self) -> Result<Docker, EngineError> {
        let mut connected = self.connected.lock().await;
        if let Some(docker) = connected.as_ref() {
            return Ok(docker.clone());
        }
        let unreachable = |source| EngineError::Unreachable {
            path: self.socket.clone(),
            source,
        };
        let docker = Docker::connect_with_unix(
            &self.socket.to_string_lossy(),
            TIMEOUT_SECS,
            API_DEFAULT_VERSION,
        )
        .map_err(unreachable)?
        .negotiate_version()
        .await
        .map_err(unreachable)?;
        let info = docker.info().await.map_err(unreachable)?;
        let rootless = info
            .security_options
            .unwrap_or_default()
            .iter()
            .any(|option| option.split(',').any(|part| part == ROOTLESS_OPTION));
        if !rootless {
            return Err(EngineError::NotRootless(self.socket.clone()));
        }
        *connected = Some(docker.clone());
        Ok(docker)
    }

    /// Forgets the connection, so that the next request connects again.
    ///
    /// Called when a request fails: the engine may have restarted, or been replaced.
    pub async fn reset(&self) {
        *self.connected.lock().await = None;
    }
}

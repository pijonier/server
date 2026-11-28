// SPDX-FileCopyrightText: 2026 Pijonier contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The connection to the Docker Engine of the host.
//!
//! The engine may not be up when the server starts, and may restart while it runs: the
//! connection is made at the first request that needs it, and tried again at the next request
//! for as long as it fails.

use std::path::PathBuf;
use std::sync::Arc;

use bollard::{API_DEFAULT_VERSION, Docker};
use tokio::sync::Mutex;

/// Where the Docker Engine is, and the connection to it once made.
#[derive(Clone)]
pub struct DockerHandle {
    target: Target,
    connected: Arc<Mutex<Option<Docker>>>,
}

#[derive(Clone)]
enum Target {
    /// `DOCKER_HOST` when it names a Unix socket, the engine's default socket otherwise.
    LocalDefaults,
    Unix(PathBuf),
}

/// How long a request to the engine may take, in seconds.
const TIMEOUT_SECS: u64 = 120;

impl DockerHandle {
    /// The engine named by `DOCKER_HOST`, or the one on the default local socket.
    pub fn local_defaults() -> Self {
        Self::new(Target::LocalDefaults)
    }

    /// The engine listening on the Unix socket at `path`.
    pub fn unix(path: impl Into<PathBuf>) -> Self {
        Self::new(Target::Unix(path.into()))
    }

    fn new(target: Target) -> Self {
        Self {
            target,
            connected: Arc::new(Mutex::new(None)),
        }
    }

    /// The client of the engine, connecting first when needed.
    ///
    /// The API version is negotiated with the engine at the first connection, so that an older
    /// engine is spoken to in a version it knows.
    pub async fn get(&self) -> Result<Docker, bollard::errors::Error> {
        let mut connected = self.connected.lock().await;
        if let Some(docker) = connected.as_ref() {
            return Ok(docker.clone());
        }
        let docker = match &self.target {
            Target::LocalDefaults => Docker::connect_with_local_defaults()?,
            Target::Unix(path) => Docker::connect_with_unix(
                &path.to_string_lossy(),
                TIMEOUT_SECS,
                API_DEFAULT_VERSION,
            )?,
        };
        let docker = docker.negotiate_version().await?;
        *connected = Some(docker.clone());
        Ok(docker)
    }
}

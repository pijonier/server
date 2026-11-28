// SPDX-FileCopyrightText: 2026 Pijonier contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Unix socket the server listens on.
//!
//! The server listens on no network port. Only its own user can open the socket; a device
//! reaches it over SSH, by forwarding the socket.

use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

use tokio::net::{UnixListener, UnixStream};

/// The file name of the socket in its directory.
const SOCKET_NAME: &str = "server.sock";

/// The socket's default path: `$XDG_RUNTIME_DIR/pijonier/server.sock`.
///
/// `None` when the user has no runtime directory, in which case the path has to be given.
pub fn default_path() -> Option<PathBuf> {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(Path::new(&runtime_dir).join("pijonier").join(SOCKET_NAME))
}

/// Why the server could not listen.
#[derive(Debug, thiserror::Error)]
pub enum BindError {
    #[error("another pijonier server is already listening on {0}")]
    InUse(PathBuf),
    #[error("cannot listen on {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
}

/// Listens on `path`, readable and writable by the server's user only.
///
/// The parent directory is created when missing, with access for the user only. A socket left
/// behind by a server that is gone is replaced; one that still answers is not.
pub async fn bind(path: &Path) -> Result<UnixListener, BindError> {
    let io_error = |source| BindError::Io {
        path: path.to_owned(),
        source,
    };
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .map_err(io_error)?;
    }
    match UnixStream::connect(path).await {
        Ok(_) => return Err(BindError::InUse(path.to_owned())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        // Nothing answers on a socket left behind by a server that is gone. Anything else at
        // that path is left alone, and binding then fails.
        Err(_) if is_socket(path) => fs::remove_file(path).map_err(io_error)?,
        Err(_) => {}
    }
    let listener = UnixListener::bind(path).map_err(io_error)?;
    fs::set_permissions(path, Permissions::from_mode(0o600)).map_err(io_error)?;
    Ok(listener)
}

fn is_socket(path: &Path) -> bool {
    use std::os::unix::fs::FileTypeExt;
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_socket())
}

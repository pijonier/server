// SPDX-FileCopyrightText: 2026 Pijonier contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::os::unix::fs::PermissionsExt;

use pijonier::socket::{BindError, bind};

#[tokio::test]
async fn the_socket_and_its_directory_are_for_the_user_only() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("pijonier").join("server.sock");

    let _listener = bind(&socket).await.unwrap();

    let mode =
        |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&socket), 0o600);
    assert_eq!(mode(socket.parent().unwrap()), 0o700);
}

#[tokio::test]
async fn a_socket_left_behind_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("server.sock");
    // A listener dropped without removing its file leaves a socket nothing answers on.
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());

    assert!(bind(&socket).await.is_ok());
}

#[tokio::test]
async fn a_server_already_listening_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("server.sock");
    let _first = bind(&socket).await.unwrap();

    let second = bind(&socket).await;

    assert!(matches!(second, Err(BindError::InUse(_))), "{second:?}");
}

#[tokio::test]
async fn a_file_that_is_not_a_socket_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.sock");
    std::fs::write(&path, "not a socket").unwrap();

    let result = bind(&path).await;

    assert!(matches!(result, Err(BindError::Io { .. })), "{result:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "not a socket");
}

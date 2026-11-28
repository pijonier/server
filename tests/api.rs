// SPDX-FileCopyrightText: 2026 Pijonier contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The API against a fake Docker Engine: a small HTTP server on a Unix socket that answers the
//! one request the server makes, with a made-up container list.

use std::path::Path;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::extract::{RawQuery, State};
use axum::http::{Request, StatusCode};
use axum::routing::get;
use http_body_util::BodyExt;
use pijonier::api::{AppState, router};
use pijonier::docker::DockerHandle;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tower::ServiceExt;

/// Two dev containers and one ordinary container, as `GET /containers/json` answers them.
fn containers() -> Value {
    json!([
        {
            "Id": "1111",
            "Names": ["/zeta-devcontainer"],
            "Image": "vsc-zeta-example",
            "Created": 1_700_000_100,
            "State": "exited",
            "Status": "Exited (0) 2 days ago",
            "Labels": {
                "devcontainer.local_folder": "/home/example/src/zeta",
                "devcontainer.config_file": "/home/example/src/zeta/.devcontainer/devcontainer.json"
            }
        },
        {
            "Id": "2222",
            "Names": ["/alpha-devcontainer"],
            "Image": "vsc-alpha-example",
            "Created": 1_700_000_000,
            "State": "running",
            "Status": "Up 3 hours",
            "Labels": { "devcontainer.local_folder": "/home/example/src/alpha" }
        },
        {
            "Id": "3333",
            "Names": ["/a-database"],
            "Image": "example-db",
            "Created": 1_700_000_000,
            "State": "running",
            "Status": "Up 3 hours",
            "Labels": {}
        }
    ])
}

/// Serves a fake Docker Engine on `path`, and returns where the query strings it receives go.
async fn fake_docker(path: &Path) -> Arc<Mutex<Vec<String>>> {
    let queries = Arc::new(Mutex::new(Vec::new()));
    let list = get(
        |State(queries): State<Arc<Mutex<Vec<String>>>>, RawQuery(query): RawQuery| async move {
            queries.lock().unwrap().push(query.unwrap_or_default());
            axum::Json(containers())
        },
    );
    // The client puts the API version in the path once it has negotiated one.
    let app = Router::new()
        .route("/containers/json", list.clone())
        .route("/{version}/containers/json", list)
        .route(
            "/version",
            get(|| async { axum::Json(json!({ "ApiVersion": "1.47" })) }),
        )
        .with_state(queries.clone());
    let listener = UnixListener::bind(path).unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    queries
}

fn docker_at(path: &Path) -> DockerHandle {
    DockerHandle::unix(path)
}

async fn get_json(app: Router, uri: &str) -> (StatusCode, Value) {
    let response = app
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn projects_are_the_dev_containers_sorted_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let docker_socket = dir.path().join("docker.sock");
    let queries = fake_docker(&docker_socket).await;
    let app = router(AppState {
        docker: docker_at(&docker_socket),
    });

    let (status, body) = get_json(app, "/v1/projects").await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!([
            {
                "name": "alpha",
                "folder": "/home/example/src/alpha",
                "config_file": null,
                "container": {
                    "id": "2222",
                    "name": "alpha-devcontainer",
                    "image": "vsc-alpha-example",
                    "state": "running",
                    "status": "Up 3 hours",
                    "created": 1_700_000_000
                }
            },
            {
                "name": "zeta",
                "folder": "/home/example/src/zeta",
                "config_file": "/home/example/src/zeta/.devcontainer/devcontainer.json",
                "container": {
                    "id": "1111",
                    "name": "zeta-devcontainer",
                    "image": "vsc-zeta-example",
                    "state": "stopped",
                    "status": "Exited (0) 2 days ago",
                    "created": 1_700_000_100
                }
            }
        ])
    );
    // Stopped containers are asked for too, and only those of dev containers.
    let queries = queries.lock().unwrap();
    assert_eq!(queries.len(), 1);
    let query = urlencoding_decode(&queries[0]);
    assert!(query.contains("all=true"), "{query}");
    assert!(query.contains("devcontainer.local_folder"), "{query}");
}

#[tokio::test]
async fn an_engine_that_does_not_answer_is_a_bad_gateway_with_a_message() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(AppState {
        docker: docker_at(&dir.path().join("no-docker.sock")),
    });

    let (status, body) = get_json(app, "/v1/projects").await;

    assert_eq!(status, StatusCode::BAD_GATEWAY);
    let message = body["error"].as_str().unwrap();
    assert!(
        message.starts_with("The Docker Engine of the host did not answer"),
        "{message}"
    );
}

#[tokio::test]
async fn an_engine_that_comes_up_later_is_reached_at_the_next_request() {
    let dir = tempfile::tempdir().unwrap();
    let docker_socket = dir.path().join("docker.sock");
    let app = router(AppState {
        docker: docker_at(&docker_socket),
    });
    let (status, _) = get_json(app.clone(), "/v1/projects").await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);

    fake_docker(&docker_socket).await;
    let (status, body) = get_json(app, "/v1/projects").await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn the_version_is_the_crate_version() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(AppState {
        docker: docker_at(&dir.path().join("no-docker.sock")),
    });

    let (status, body) = get_json(app, "/v1/version").await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({ "version": env!("CARGO_PKG_VERSION") }));
}

#[tokio::test]
async fn the_api_is_served_on_its_unix_socket() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("run").join("server.sock");
    let listener = pijonier::socket::bind(&socket).await.unwrap();
    let app = router(AppState {
        docker: docker_at(&dir.path().join("no-docker.sock")),
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let mut stream = UnixStream::connect(&socket).await.unwrap();
    stream
        .write_all(b"GET /v1/version HTTP/1.1\r\nHost: pijonier\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();

    assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
    assert!(response.contains(env!("CARGO_PKG_VERSION")), "{response}");
}

/// Decodes the `%XX` escapes of a query string, enough to read the filters back.
fn urlencoding_decode(query: &str) -> String {
    let bytes = query.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap();
            decoded.push(u8::from_str_radix(hex, 16).unwrap());
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(decoded).unwrap()
}

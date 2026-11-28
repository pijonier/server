// SPDX-FileCopyrightText: 2026 Pijonier contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The API against a fake container engine: a small HTTP server on a Unix socket that answers
//! the few requests the server makes, with made-up data.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::extract::{RawQuery, State};
use axum::http::{Request, StatusCode};
use axum::routing::get;
use http_body_util::BodyExt;
use pijonier::api::{AppState, router};
use pijonier::engine::Engine;
use pijonier::store::Store;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tower::ServiceExt;

/// Containers as `GET /containers/json` answers them: one per declared project, one of a project
/// nobody declared, and one with no Pijonier label at all.
fn containers() -> Value {
    json!([
        {
            "Id": "1111",
            "Names": ["/acme-dev"],
            "Image": "example-acme",
            "Created": 1_700_000_100,
            "State": "running",
            "Status": "Up 3 hours",
            "Labels": { "pijonier.project": "acme" }
        },
        {
            "Id": "2222",
            "Names": ["/stranger-dev"],
            "Image": "example-stranger",
            "Created": 1_700_000_000,
            "State": "running",
            "Status": "Up 3 hours",
            "Labels": { "pijonier.project": "stranger" }
        },
        {
            "Id": "3333",
            "Names": ["/a-database"],
            "Image": "example-db",
            "Created": 1_700_000_000,
            "State": "exited",
            "Status": "Exited (0) 2 days ago",
            "Labels": {}
        }
    ])
}

/// Serves a fake engine on `path`, rootless or not, and returns where the query strings of its
/// container listings go.
async fn fake_engine(path: &Path, rootless: bool) -> Arc<Mutex<Vec<String>>> {
    let queries = Arc::new(Mutex::new(Vec::new()));
    let list = get(
        |State(queries): State<Arc<Mutex<Vec<String>>>>, RawQuery(query): RawQuery| async move {
            queries.lock().unwrap().push(query.unwrap_or_default());
            axum::Json(containers())
        },
    );
    let security_options = if rootless {
        json!(["name=seccomp,profile=default", "name=rootless"])
    } else {
        json!(["name=seccomp,profile=default"])
    };
    let info = get(move || {
        let security_options = security_options.clone();
        async move { axum::Json(json!({ "SecurityOptions": security_options })) }
    });
    let version = get(|| async { axum::Json(json!({ "ApiVersion": "1.47" })) });
    // The client puts the API version in the path once it has negotiated one.
    let app = Router::new()
        .route("/containers/json", list.clone())
        .route("/{version}/containers/json", list)
        .route("/info", info.clone())
        .route("/{version}/info", info)
        .route("/version", version)
        .with_state(queries.clone());
    let listener = UnixListener::bind(path).unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    queries
}

/// A project folder holding a `devcontainer.json`.
fn project_folder(dir: &TempDir, name: &str) -> PathBuf {
    let folder = dir.path().join("src").join(name);
    std::fs::create_dir_all(folder.join(".devcontainer")).unwrap();
    std::fs::write(folder.join(".devcontainer/devcontainer.json"), "{}").unwrap();
    folder
}

fn app(engine_socket: &Path) -> Router {
    router(AppState {
        engine: Engine::new(engine_socket),
        store: Store::in_memory().unwrap(),
    })
}

async fn request(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    (status, body)
}

async fn get_json(app: &Router, uri: &str) -> (StatusCode, Value) {
    request(app, Request::get(uri).body(Body::empty()).unwrap()).await
}

async fn add(app: &Router, name: &str, folder: &Path) -> (StatusCode, Value) {
    let body = json!({ "name": name, "folder": folder }).to_string();
    request(
        app,
        Request::post("/v1/projects")
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap(),
    )
    .await
}

#[tokio::test]
async fn declared_projects_are_listed_with_their_containers_only() {
    let dir = tempfile::tempdir().unwrap();
    let engine = dir.path().join("engine.sock");
    let queries = fake_engine(&engine, true).await;
    let app = app(&engine);
    let acme = project_folder(&dir, "acme");
    let zeta = project_folder(&dir, "zeta");
    assert_eq!(add(&app, "zeta", &zeta).await.0, StatusCode::CREATED);
    assert_eq!(add(&app, "acme", &acme).await.0, StatusCode::CREATED);

    let (status, body) = get_json(&app, "/v1/projects").await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({
            "projects": [
                {
                    "name": "acme",
                    "folder": acme,
                    "container": {
                        "id": "1111",
                        "name": "acme-dev",
                        "image": "example-acme",
                        "state": "running",
                        "status": "Up 3 hours",
                        "created": 1_700_000_100
                    }
                },
                { "name": "zeta", "folder": zeta, "container": null }
            ],
            "engine_error": null
        })
    );
    // Stopped containers are asked for too, and only those carrying the project label.
    let queries = queries.lock().unwrap();
    let query = percent_decode(queries.last().unwrap());
    assert!(query.contains("all=true"), "{query}");
    assert!(query.contains("pijonier.project"), "{query}");
}

#[tokio::test]
async fn an_engine_that_runs_as_root_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let engine = dir.path().join("engine.sock");
    let queries = fake_engine(&engine, false).await;
    let app = app(&engine);
    add(&app, "acme", &project_folder(&dir, "acme")).await;

    let (status, body) = get_json(&app, "/v1/projects").await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["projects"][0]["container"], Value::Null);
    let error = body["engine_error"].as_str().unwrap();
    assert!(error.contains("runs as root"), "{error}");
    assert!(queries.lock().unwrap().is_empty(), "containers were listed");
}

#[tokio::test]
async fn projects_are_listed_while_the_engine_is_down_and_reached_once_it_is_up() {
    let dir = tempfile::tempdir().unwrap();
    let engine = dir.path().join("engine.sock");
    let app = app(&engine);
    add(&app, "acme", &project_folder(&dir, "acme")).await;

    let (status, body) = get_json(&app, "/v1/projects").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["projects"][0]["name"], "acme");
    assert_eq!(body["projects"][0]["container"], Value::Null);
    let error = body["engine_error"].as_str().unwrap();
    assert!(error.contains("did not answer"), "{error}");

    fake_engine(&engine, true).await;
    let (_, body) = get_json(&app, "/v1/projects").await;
    assert_eq!(body["engine_error"], Value::Null);
    assert_eq!(body["projects"][0]["container"]["id"], "1111");
}

#[tokio::test]
async fn a_project_is_declared_once_with_a_valid_name_and_a_devcontainer() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(&dir.path().join("engine.sock"));
    let acme = project_folder(&dir, "acme");

    assert_eq!(add(&app, "acme", &acme).await.0, StatusCode::CREATED);

    let (status, body) = add(&app, "acme", &project_folder(&dir, "other")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (status, body) = add(&app, "Not A Name", &acme).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = add(&app, "empty", dir.path()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("devcontainer.json")
    );
}

#[tokio::test]
async fn a_removed_project_is_no_longer_listed() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(&dir.path().join("engine.sock"));
    add(&app, "acme", &project_folder(&dir, "acme")).await;
    let delete = || {
        Request::delete("/v1/projects/acme")
            .body(Body::empty())
            .unwrap()
    };

    assert_eq!(request(&app, delete()).await.0, StatusCode::NO_CONTENT);
    assert_eq!(request(&app, delete()).await.0, StatusCode::NOT_FOUND);
    let (_, body) = get_json(&app, "/v1/projects").await;
    assert_eq!(body["projects"], json!([]));
}

#[tokio::test]
async fn the_api_is_served_on_its_unix_socket() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("run").join("server.sock");
    let listener = pijonier::socket::bind(&socket).await.unwrap();
    let app = app(&dir.path().join("engine.sock"));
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
fn percent_decode(query: &str) -> String {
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

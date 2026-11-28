// SPDX-FileCopyrightText: 2026 Pijonier contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The HTTP API that `pij` and the apps speak, with JSON bodies.
//!
//! Every route is under `/v1`. An error is answered with a JSON object holding one `error`
//! string, written for the person who will read it in an app.

use std::collections::HashMap;
use std::path::PathBuf;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::engine::{Engine, EngineError};
use crate::projects::{self, Container, Project};
use crate::store::{Declared, Store, StoreError};

/// What the routes share.
#[derive(Clone)]
pub struct AppState {
    pub engine: Engine,
    pub store: Store,
}

/// The routes of the API.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/v1/version", get(version))
        .route("/v1/projects", get(list_projects).post(add_project))
        .route("/v1/projects/{name}", delete(remove_project))
        .with_state(state)
}

#[derive(Debug, Serialize)]
struct Version {
    version: &'static str,
}

async fn version() -> Json<Version> {
    Json(Version {
        version: env!("CARGO_PKG_VERSION"),
    })
}

/// The projects, and why their containers are missing when the engine did not answer.
#[derive(Debug, Serialize)]
struct ProjectList {
    projects: Vec<Project>,
    /// `null` when the engine answered; otherwise what went wrong, and every `container` is
    /// `null` because it is not known.
    engine_error: Option<String>,
}

/// Lists the declared projects. They are listed even when the engine does not answer: the
/// list is the server's own, only the containers' state comes from the engine.
async fn list_projects(State(state): State<AppState>) -> Result<Json<ProjectList>, ApiError> {
    let declared = state.store.projects()?;
    let (containers, engine_error) = match engine_containers(&state.engine).await {
        Ok(containers) => (containers, None),
        Err(error) => {
            tracing::warn!(%error, "container engine request failed");
            (HashMap::new(), Some(error.to_string()))
        }
    };
    Ok(Json(ProjectList {
        projects: projects::join(declared, containers),
        engine_error,
    }))
}

async fn engine_containers(engine: &Engine) -> Result<HashMap<String, Container>, EngineError> {
    let docker = engine.get().await?;
    match projects::containers(&docker).await {
        Ok(containers) => Ok(containers),
        Err(source) => {
            // The engine may have restarted or been replaced: connect afresh next time.
            engine.reset().await;
            Err(EngineError::Unreachable {
                path: engine.socket().to_owned(),
                source,
            })
        }
    }
}

#[derive(Debug, Deserialize)]
struct NewProject {
    name: String,
    folder: PathBuf,
}

/// Declares a project. Nothing is created in the engine yet.
async fn add_project(
    State(state): State<AppState>,
    Json(new): Json<NewProject>,
) -> Result<(StatusCode, Json<Project>), ApiError> {
    let declared = Declared {
        name: new.name,
        folder: new.folder,
    };
    projects::validate(&declared).map_err(|error| ApiError {
        status: StatusCode::UNPROCESSABLE_ENTITY,
        message: error.to_string(),
    })?;
    state.store.add(&declared)?;
    tracing::info!(name = %declared.name, folder = %declared.folder.display(), "project added");
    Ok((
        StatusCode::CREATED,
        Json(Project {
            name: declared.name,
            folder: declared.folder,
            container: None,
        }),
    ))
}

/// Forgets a project. Its container, if it has one, is left as it is in the engine.
async fn remove_project(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    if state.store.remove(&name)? {
        tracing::info!(%name, "project removed");
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError {
            status: StatusCode::NOT_FOUND,
            message: format!("no project is named {name}"),
        })
    }
}

/// An error, as the API answers it.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl From<StoreError> for ApiError {
    fn from(error: StoreError) -> Self {
        let status = match error {
            StoreError::Duplicate => StatusCode::CONFLICT,
            StoreError::Sqlite(_) | StoreError::Io(_) | StoreError::TooNew(_) => {
                tracing::error!(%error, "state file request failed");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        Self {
            status,
            message: error.to_string(),
        }
    }
}

#[derive(Serialize)]
struct ErrorBody {
    error: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ErrorBody {
                error: self.message,
            }),
        )
            .into_response()
    }
}

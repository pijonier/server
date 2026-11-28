// SPDX-FileCopyrightText: 2026 Pijonier contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The HTTP API that `pij` and the apps speak, with JSON bodies.
//!
//! Every route is under `/v1`. An error is answered with a JSON object holding one `error`
//! string, written for the person who will read it in an app.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

use crate::docker::DockerHandle;
use crate::projects::{self, Project};

/// What the routes share.
#[derive(Clone)]
pub struct AppState {
    pub docker: DockerHandle,
}

/// The routes of the API.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/v1/version", get(version))
        .route("/v1/projects", get(list_projects))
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

async fn list_projects(State(state): State<AppState>) -> Result<Json<Vec<Project>>, ApiError> {
    let docker = state.docker.get().await.map_err(ApiError::docker)?;
    let projects = projects::list(&docker).await.map_err(ApiError::docker)?;
    Ok(Json(projects))
}

/// An error, as the API answers it.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    /// The Docker Engine did not answer, or refused: the server works, what it relies on does not.
    fn docker(error: bollard::errors::Error) -> Self {
        tracing::warn!(%error, "Docker Engine request failed");
        Self {
            status: StatusCode::BAD_GATEWAY,
            message: format!("The Docker Engine of the host did not answer: {error}"),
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

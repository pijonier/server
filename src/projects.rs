// SPDX-FileCopyrightText: 2026 Pijonier contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Projects: the dev containers of the host, read from the Docker Engine.
//!
//! A dev container is recognized by the labels the reference devcontainer CLI puts on every
//! container it creates; nothing has to be registered with the server for it to be listed.

use std::collections::HashMap;
use std::path::Path;

use bollard::Docker;
use bollard::models::{ContainerSummary, ContainerSummaryStateEnum};
use bollard::query_parameters::ListContainersOptionsBuilder;
use serde::{Deserialize, Serialize};

/// The folder on the host that a dev container was started from.
pub const LOCAL_FOLDER_LABEL: &str = "devcontainer.local_folder";
/// The `devcontainer.json` a dev container was built from.
pub const CONFIG_FILE_LABEL: &str = "devcontainer.config_file";

/// A project: a dev container and the folder it works on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// The last component of the folder, which is what people call the project.
    pub name: String,
    /// The folder on the host the dev container was started from.
    pub folder: String,
    /// The `devcontainer.json` it was built from, when the container says so.
    pub config_file: Option<String>,
    pub container: Container,
}

/// The container of a project, as the Docker Engine reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Container {
    pub id: String,
    /// The container's name, without Docker's leading slash.
    pub name: String,
    pub image: String,
    pub state: State,
    /// Docker's own summary, such as "Up 3 hours" or "Exited (0) 2 days ago".
    pub status: String,
    /// When the container was created, in seconds since the Unix epoch.
    pub created: i64,
}

/// What a container is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Created and never started.
    Created,
    Running,
    Paused,
    Restarting,
    Stopping,
    /// Not running: it exited, or was stopped.
    Stopped,
    Removing,
    Dead,
    /// A state this version of the server does not know.
    Unknown,
}

impl From<Option<ContainerSummaryStateEnum>> for State {
    fn from(state: Option<ContainerSummaryStateEnum>) -> Self {
        match state {
            Some(ContainerSummaryStateEnum::CREATED) => State::Created,
            Some(ContainerSummaryStateEnum::RUNNING) => State::Running,
            Some(ContainerSummaryStateEnum::PAUSED) => State::Paused,
            Some(ContainerSummaryStateEnum::RESTARTING) => State::Restarting,
            Some(ContainerSummaryStateEnum::STOPPING) => State::Stopping,
            Some(ContainerSummaryStateEnum::EXITED) => State::Stopped,
            Some(ContainerSummaryStateEnum::REMOVING) => State::Removing,
            Some(ContainerSummaryStateEnum::DEAD) => State::Dead,
            Some(ContainerSummaryStateEnum::EMPTY) | None => State::Unknown,
        }
    }
}

/// Lists the projects of the host, sorted by name.
///
/// Every container carrying [`LOCAL_FOLDER_LABEL`] is listed, running or not. Two containers
/// started from the same folder are two entries: the devcontainer CLI normally reuses one, so a
/// second one is worth seeing.
pub async fn list(docker: &Docker) -> Result<Vec<Project>, bollard::errors::Error> {
    let filters = HashMap::from([("label", vec![LOCAL_FOLDER_LABEL])]);
    let options = ListContainersOptionsBuilder::new()
        .all(true)
        .filters(&filters)
        .build();
    let containers = docker.list_containers(Some(options)).await?;
    Ok(from_containers(containers))
}

/// Turns the containers the Docker Engine lists into projects, sorted by name, then by
/// creation time. Containers without [`LOCAL_FOLDER_LABEL`] are left out.
pub fn from_containers(containers: Vec<ContainerSummary>) -> Vec<Project> {
    let mut projects: Vec<Project> = containers.into_iter().filter_map(from_container).collect();
    projects.sort_by(|a, b| {
        (&a.name, &a.folder, a.container.created).cmp(&(&b.name, &b.folder, b.container.created))
    });
    projects
}

fn from_container(summary: ContainerSummary) -> Option<Project> {
    let mut labels = summary.labels.unwrap_or_default();
    let folder = labels.remove(LOCAL_FOLDER_LABEL)?;
    let name = Path::new(&folder)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| folder.clone());
    let container_name = summary
        .names
        .unwrap_or_default()
        .into_iter()
        .next()
        .map(|name| name.trim_start_matches('/').to_owned())
        .unwrap_or_default();
    Some(Project {
        name,
        config_file: labels.remove(CONFIG_FILE_LABEL),
        folder,
        container: Container {
            id: summary.id.unwrap_or_default(),
            name: container_name,
            image: summary.image.unwrap_or_default(),
            state: summary.state.into(),
            status: summary.status.unwrap_or_default(),
            created: summary.created.unwrap_or_default(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(
        id: &str,
        folder: Option<&str>,
        state: ContainerSummaryStateEnum,
    ) -> ContainerSummary {
        let mut labels = HashMap::new();
        if let Some(folder) = folder {
            labels.insert(LOCAL_FOLDER_LABEL.to_owned(), folder.to_owned());
        }
        ContainerSummary {
            id: Some(id.to_owned()),
            names: Some(vec![format!("/{id}-name")]),
            image: Some("example-image".to_owned()),
            labels: Some(labels),
            state: Some(state),
            status: Some("Up 3 hours".to_owned()),
            created: Some(1_700_000_000),
            ..Default::default()
        }
    }

    #[test]
    fn a_dev_container_becomes_a_project_named_after_its_folder() {
        let projects = from_containers(vec![summary(
            "abc",
            Some("/home/example/src/acme"),
            ContainerSummaryStateEnum::RUNNING,
        )]);
        assert_eq!(projects.len(), 1);
        let project = &projects[0];
        assert_eq!(project.name, "acme");
        assert_eq!(project.folder, "/home/example/src/acme");
        assert_eq!(project.config_file, None);
        assert_eq!(project.container.name, "abc-name");
        assert_eq!(project.container.state, State::Running);
    }

    #[test]
    fn a_container_without_the_label_is_not_a_project() {
        let projects = from_containers(vec![summary(
            "abc",
            None,
            ContainerSummaryStateEnum::RUNNING,
        )]);
        assert!(projects.is_empty());
    }

    #[test]
    fn projects_are_sorted_by_name() {
        let projects = from_containers(vec![
            summary("b", Some("/src/zeta"), ContainerSummaryStateEnum::EXITED),
            summary("a", Some("/src/alpha"), ContainerSummaryStateEnum::PAUSED),
        ]);
        let names: Vec<_> = projects.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["alpha", "zeta"]);
        assert_eq!(projects[0].container.state, State::Paused);
        assert_eq!(projects[1].container.state, State::Stopped);
    }

    #[test]
    fn a_folder_at_the_root_keeps_its_whole_path_as_name() {
        let projects = from_containers(vec![summary(
            "a",
            Some("/"),
            ContainerSummaryStateEnum::CREATED,
        )]);
        assert_eq!(projects[0].name, "/");
    }
}

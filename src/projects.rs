// SPDX-FileCopyrightText: 2026 Pijonier contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Projects: the declared dev containers, and the state of their containers in the engine.
//!
//! A project is declared with a name and the folder that holds its `devcontainer.json`. Its
//! container is the one carrying [`PROJECT_LABEL`] with the project's name, which the server
//! sets when it creates the container (`devcontainer up --id-label`). A container without that
//! label, or with the name of a project that is not declared, is ignored.

use std::collections::HashMap;
use std::path::PathBuf;

use bollard::Docker;
use bollard::models::{ContainerSummary, ContainerSummaryStateEnum};
use bollard::query_parameters::ListContainersOptionsBuilder;
use serde::{Deserialize, Serialize};

use crate::store::Declared;

/// The label that ties a container to its project, by the project's name.
pub const PROJECT_LABEL: &str = "pijonier.project";

/// The places the reference devcontainer CLI looks for a configuration, in a project's folder.
const CONFIG_FILES: &[&str] = &[".devcontainer/devcontainer.json", ".devcontainer.json"];

/// A project and its container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    /// The folder on the host that holds its `devcontainer.json`.
    pub folder: PathBuf,
    /// Its container, `None` when it has none yet, or when the engine did not answer.
    pub container: Option<Container>,
}

/// The container of a project, as the engine reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Container {
    pub id: String,
    /// The container's name, without the engine's leading slash.
    pub name: String,
    pub image: String,
    pub state: State,
    /// The engine's own summary, such as "Up 3 hours" or "Exited (0) 2 days ago".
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

/// Why a project cannot be declared.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum InvalidProject {
    #[error(
        "a project's name is 1 to 63 lowercase letters, digits and hyphens, starting with a letter or a digit"
    )]
    Name,
    #[error("the folder must be an absolute path")]
    RelativeFolder,
    #[error("{} holds no .devcontainer/devcontainer.json nor .devcontainer.json", .0.display())]
    NoDevcontainer(PathBuf),
}

/// Checks what a project is declared with: a name that fits in a label, a file name and a URL,
/// and a folder that holds a devcontainer configuration.
pub fn validate(project: &Declared) -> Result<(), InvalidProject> {
    let name = project.name.as_bytes();
    let name_ok = (1..=63).contains(&name.len())
        && name[0].is_ascii_alphanumeric()
        && name
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-');
    if !name_ok {
        return Err(InvalidProject::Name);
    }
    if !project.folder.is_absolute() {
        return Err(InvalidProject::RelativeFolder);
    }
    if !CONFIG_FILES
        .iter()
        .any(|file| project.folder.join(file).is_file())
    {
        return Err(InvalidProject::NoDevcontainer(project.folder.clone()));
    }
    Ok(())
}

/// The containers of the engine that carry [`PROJECT_LABEL`], by project name.
///
/// When two containers carry the same name, the most recent one is the project's.
pub async fn containers(
    docker: &Docker,
) -> Result<HashMap<String, Container>, bollard::errors::Error> {
    let filters = HashMap::from([("label", vec![PROJECT_LABEL])]);
    let options = ListContainersOptionsBuilder::new()
        .all(true)
        .filters(&filters)
        .build();
    Ok(by_project(docker.list_containers(Some(options)).await?))
}

/// Joins the declared projects with their containers, keeping the order of `declared`.
pub fn join(declared: Vec<Declared>, mut containers: HashMap<String, Container>) -> Vec<Project> {
    declared
        .into_iter()
        .map(|project| Project {
            container: containers.remove(&project.name),
            name: project.name,
            folder: project.folder,
        })
        .collect()
}

fn by_project(summaries: Vec<ContainerSummary>) -> HashMap<String, Container> {
    let mut containers: HashMap<String, Container> = HashMap::new();
    for summary in summaries {
        let Some((project, container)) = from_summary(summary) else {
            continue;
        };
        match containers.get(&project) {
            Some(existing) if existing.created >= container.created => {}
            _ => {
                containers.insert(project, container);
            }
        }
    }
    containers
}

fn from_summary(summary: ContainerSummary) -> Option<(String, Container)> {
    let project = summary.labels.unwrap_or_default().remove(PROJECT_LABEL)?;
    let name = summary
        .names
        .unwrap_or_default()
        .into_iter()
        .next()
        .map(|name| name.trim_start_matches('/').to_owned())
        .unwrap_or_default();
    Some((
        project,
        Container {
            id: summary.id.unwrap_or_default(),
            name,
            image: summary.image.unwrap_or_default(),
            state: summary.state.into(),
            status: summary.status.unwrap_or_default(),
            created: summary.created.unwrap_or_default(),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(id: &str, project: Option<&str>, created: i64) -> ContainerSummary {
        let mut labels = HashMap::new();
        if let Some(project) = project {
            labels.insert(PROJECT_LABEL.to_owned(), project.to_owned());
        }
        ContainerSummary {
            id: Some(id.to_owned()),
            names: Some(vec![format!("/{id}-name")]),
            image: Some("example-image".to_owned()),
            labels: Some(labels),
            state: Some(ContainerSummaryStateEnum::RUNNING),
            status: Some("Up 3 hours".to_owned()),
            created: Some(created),
            ..Default::default()
        }
    }

    fn declared(name: &str, folder: impl Into<PathBuf>) -> Declared {
        Declared {
            name: name.to_owned(),
            folder: folder.into(),
        }
    }

    #[test]
    fn a_container_without_the_label_belongs_to_no_project() {
        assert!(by_project(vec![summary("a", None, 1)]).is_empty());
    }

    #[test]
    fn the_most_recent_container_of_a_project_is_its_container() {
        let containers = by_project(vec![
            summary("old", Some("acme"), 1),
            summary("new", Some("acme"), 2),
            summary("older", Some("acme"), 0),
        ]);
        assert_eq!(containers["acme"].id, "new");
        assert_eq!(containers["acme"].name, "new-name");
    }

    #[test]
    fn only_declared_projects_are_listed_with_or_without_a_container() {
        let containers = by_project(vec![
            summary("a", Some("acme"), 1),
            summary("b", Some("undeclared"), 1),
        ]);
        let projects = join(
            vec![declared("acme", "/src/acme"), declared("zeta", "/src/zeta")],
            containers,
        );
        assert_eq!(projects.len(), 2);
        assert_eq!(projects[0].container.as_ref().unwrap().id, "a");
        assert_eq!(projects[1].container, None);
    }

    #[test]
    fn a_name_fits_in_a_label_a_file_name_and_a_url() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".devcontainer.json"), "{}").unwrap();
        for good in ["acme", "a", "acme-2", "0day"] {
            assert_eq!(validate(&declared(good, dir.path())), Ok(()), "{good}");
        }
        let long = "a".repeat(64);
        for bad in [
            "",
            "-acme",
            "Acme",
            "ac me",
            "acme/x",
            "acmé",
            long.as_str(),
        ] {
            assert_eq!(
                validate(&declared(bad, dir.path())),
                Err(InvalidProject::Name),
                "{bad}"
            );
        }
    }

    #[test]
    fn the_folder_is_absolute_and_holds_a_devcontainer() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            validate(&declared("acme", "src/acme")),
            Err(InvalidProject::RelativeFolder)
        );
        assert_eq!(
            validate(&declared("acme", dir.path())),
            Err(InvalidProject::NoDevcontainer(dir.path().to_owned()))
        );
        std::fs::create_dir(dir.path().join(".devcontainer")).unwrap();
        std::fs::write(dir.path().join(".devcontainer/devcontainer.json"), "{}").unwrap();
        assert_eq!(validate(&declared("acme", dir.path())), Ok(()));
    }
}

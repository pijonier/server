# AGENTS.md — Pijonier `server`

The server: it runs on the machine that hosts the dev containers, and drives them for the apps and `pij`. The org-wide rules (language, public and generic, commits, git workflow) are in
[`pijonier/.dev`](https://github.com/pijonier/.dev/blob/main/AGENTS.md) and apply here; what to
build, and in what order, is in [`pijonier/spec`](https://github.com/pijonier/spec).

## Scope

- The server's executable, its tests and its packaging for the host.

## Commit scopes

`scopes.json`: `server`, `docs`, `ai`, `ci`, `deps`.

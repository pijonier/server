# Pijonier — server

The server: it runs on the machine that hosts the dev containers, and drives them for the apps and `pij`.

[Pijonier](https://github.com/pijonier/spec) runs your dev containers and coding agents from any
of your devices, without a terminal. What it is, how it is built and in what order are written
in [`spec`](https://github.com/pijonier/spec).

## What it does today

`pijonier serve` keeps the list of projects and answers HTTP with JSON on a Unix socket,
`$XDG_RUNTIME_DIR/pijonier/server.sock` by default:

| Route | Answer |
| --- | --- |
| `GET /v1/version` | The server's version |
| `GET /v1/projects` | The declared projects, each with its container's state, or `null` |
| `POST /v1/projects` | Declares a project: `{"name": "acme", "folder": "/path/to/acme"}` |
| `DELETE /v1/projects/{name}` | Forgets a project; its container is left as it is |

- **Projects are declared.** A project is a name and a folder that holds a
  `.devcontainer/devcontainer.json` or a `.devcontainer.json`; the list lives in
  `$XDG_STATE_HOME/pijonier/state.sqlite`.
- **The engine is Pijonier's own.** The server drives a rootless container engine, Podman or
  Docker rootless, given by `--engine-socket`, and refuses one that runs as root: it never
  drives the host's own Docker. A project's container is the one carrying the label
  `pijonier.project` with the project's name; every other container is ignored.
- When the engine does not answer, the projects are still listed, with `engine_error` saying
  why their containers are unknown.

```sh
systemctl --user enable --now podman.socket
cargo run -- serve --socket /tmp/pijonier.sock \
  --engine-socket "$XDG_RUNTIME_DIR/podman/podman.sock"
curl --unix-socket /tmp/pijonier.sock http://pijonier/v1/projects
```

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The tests run against a fake container engine and need no daemon.

## License

[AGPL-3.0-or-later](LICENSE).

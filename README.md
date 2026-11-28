# Pijonier — server

The server: it runs on the machine that hosts the dev containers, and drives them for the apps and `pij`.

[Pijonier](https://github.com/pijonier/spec) runs your dev containers and coding agents from any
of your devices, without a terminal. What it is, how it is built and in what order are written
in [`spec`](https://github.com/pijonier/spec).

## What it does today

`pijonier serve` listens on a Unix socket, `$XDG_RUNTIME_DIR/pijonier/server.sock` by default,
and answers HTTP with JSON on it:

| Route | Answer |
| --- | --- |
| `GET /v1/version` | The server's version |
| `GET /v1/projects` | The dev containers of the host, with their state |

A dev container is any container carrying the `devcontainer.local_folder` label, which the
reference devcontainer CLI puts on the ones it creates. The Docker Engine is the one named by
`DOCKER_HOST`, or the default local socket.

```sh
cargo run -- serve --socket /tmp/pijonier.sock
curl --unix-socket /tmp/pijonier.sock http://pijonier/v1/projects
```

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The tests run against a fake Docker Engine and need no daemon.

## License

[AGPL-3.0-or-later](LICENSE).

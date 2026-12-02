# Help for `et-ws-pyo3-runner`

`et-ws-pyo3-runner` takes no command-line arguments; it reads its configuration from the environment.

## Environment variables

### `OTLP_AUTH_PASSWORD`

Type: string.

Password.

### `OTLP_AUTH_USERNAME`

Type: string.

Username.

### `OTLP_COLLECTOR_URL`

Type: string. Default: `http://127.0.0.1:5080/api/default/v1`.

OpenTelemetry collector URL.

### `OTLP_PROTOCOL`

Type: one of `Binary`, `JSON`. Default: `Binary`.

OpenTelemetry protocol.

### `OTLP_SERVICE_LABEL`

Type: string.

OpenTelemetry service label.

Defaults to the running executable's name, without any `-server` in it.

### `PYO3_PYTHONPATH`

Type: string. Default: empty.

`PYO3_PYTHONPATH` -- colon-separated paths prepended to `sys.path`.

Prepended before importing the module; empty by default. A directory such as `libs/python-edge-toolkit` makes the
package at its root importable. On Windows, where a drive letter's colon would split a path in two, write an absolute
path as a UNC path: `\\localhost\C$\Users\...` for `C:\Users\...`.

### `RUNNER_MODULE`

Type: string. Required.

Module to run, from `RUNNER_MODULE` (required).

### `RUNNER_TIMEOUT`

Type: string.

Optional wall-clock timeout, from `RUNNER_TIMEOUT` (e.g. `120s`, `3m`); `None` runs without a timeout.

### `WS_AGENT_ID`

Type: string.

`WS_AGENT_ID` -- request this `agent_id` on the first connect; unset gets a fresh one.

`None` is not a failure: the hub assigns an id, which the runner then holds for every rejoin.

### `WS_CONNECT_ACK_TIMEOUT`

Type: string. Default: `5s`.

How long `crate::connect_and_register` waits for the server's `et-connect-ack`.

Read from `WS_CONNECT_ACK_TIMEOUT` as a duration (e.g. `5s`, `500ms`). Unset defaults to 5s; `none`/`off`/`disabled`
waits forever (retry until the server answers).

### `WS_RECONNECT_TIMEOUT`

Type: string.

`WS_RECONNECT_TIMEOUT` -- how long to keep trying to rejoin a hub the runner has lost (e.g. `30s`, `5m`).

The runner rejoins under the id it held, and gives up once this has passed without a hub. Unset keeps trying until the
hub is back; `0s` does not rejoin, so the runner's connection ends with the hub's.

### `WS_SERVER_URL`

Type: string. Default: `ws://localhost:8080/ws`.

ws-server URL, from `WS_SERVER_URL`; defaults to the local insecure port.

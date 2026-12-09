# et-storage-service

Per-agent file storage for the edge-toolkit hub, backed by any [`object_store`](https://docs.rs/object_store)
backend.

The wire protocol (`PUT`/`GET`/`HEAD /storage/{agent_id}/{filename}`) is stable across backends; only the storage
layer beneath it is pluggable. [`StorageConfig::url`] selects the backend and defaults to a `file://` URL under
[`default_storage_folder`], so nothing needs configuring for research use; an `object_store` URL such as
`s3://bucket` points at a remote instead. Objects are addressed as `<agent_id>/<filename>` under whichever store is
in use.

Filenames are heavily restricted. A filename is one name, never a path, made only of ASCII letters, digits and `.`,
`_`, `-`, `+` and `@`, and is not a name Windows reserves, such as `con` or `nul.txt`. So it holds no space, no
`/` or `\`, and nothing a shell would read, and is never empty, `.` or `..`: the same name is then the same file on
every platform and backend, and is safe in a generated command. Any other filename is answered with `400`, before
the store is touched, so a client has to choose its names to fit; `results-2.json` does, `my results.json` does not.

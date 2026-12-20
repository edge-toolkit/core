# et_app_host

The interface between the Edge Toolkit app (`app/`) and the modules compiled into it (`modules/app/*`).

The app owns the hardware and the system around it: radios, their permissions and settings pages, and later the hub's
websocket and storage. A module owns its screens and asks the app for what it needs through an `AppHost`. Each module
exports an `AppModule`, and the app lists the modules it was built with.

This is an evolving interface, not a stable API. It grows as modules need more of the host, changes freely while it
does, and is not published. It will be specified once it settles.

## What it holds now

- `AppModule` -- a module's identity, its entry in the module list, and the screen it builds.
- `AppHost` -- the platform, the app's name as the system shows it, the `agentId` the module's tab joins a hub as,
  unique to that tab, the Bluetooth LE radio as an `ObservationSource`, and `fixAccess`, which does what the platform
  allows when a radio is refused or switched off.
- `Observation`, `RadioKind`, `SourceAccess`, `ObservationSource` and `ReplaySource`, which plays a recording back
  for tests and demonstrations.

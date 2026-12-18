# edge_toolkit

[Edge Toolkit](https://github.com/edge-toolkit/core) is a framework for running workloads across a fleet of devices --
browser tabs, phones, native processes -- that all connect to one WebSocket hub. Agents register with the hub,
exchange messages through it, and keep per-agent files in its storage. This package is the code Dart ws-modules and
apps share when they talk to the hub. It has no dependencies, so it runs anywhere Dart does: compiled to JavaScript
in a browser, natively, or in a Flutter app.

## Install

```sh
dart pub add edge_toolkit
```

## Client events

`clientEvent` wraps a module's data in the [CloudEvents 1.0](https://cloudevents.io/) envelope the hub expects of an
`et-client-event` message:

```dart
import 'dart:convert';

import 'package:edge_toolkit/edge_toolkit.dart';

final frame = jsonEncode(clientEvent('/modules/my-module', 'app', 'loaded', {'build': '1.2.3'}));
```

The event's `type` is `et.<capability>.<action>` -- `et.app.loaded` here -- and its `source` is the path the hub
serves the module from. Each call gets a fresh UUID `id` and the current UTC `time`.

## Recovery lifecycle

A process the hub's recovery supervisor watches reports what it has done through a `Lifecycle`, which sends each step
to the supervisor agent as a direct message, numbered in order:

```dart
final lifecycle = Lifecycle(socket.add, supervisorId, '/modules/my-module', jobId);
lifecycle.emit(RecoveryAction.started, 0);
lifecycle.emit(RecoveryAction.checkpointSaved, 120, bytesCount: 4096, durationMillis: 12);
```

`started` must come first. A send that throws leaves the sequence where it was, so the next event reuses its number.

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/edge-toolkit/core/blob/main/LICENSE-APACHE)
or [MIT license](https://github.com/edge-toolkit/core/blob/main/LICENSE-MIT) at your option.

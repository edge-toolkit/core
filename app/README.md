# Edge Toolkit app

One Flutter app for Android, iOS, macOS, Windows and Linux. It lends the device's hardware to the app modules
compiled into it, and runs an Edge Toolkit hub's own modules.

- **App modules** live under `modules/app/`, one Flutter package each, and are compiled into the app. A module
  provides the screens; the app provides the hardware, its permissions and settings, and the hub, which a module joins
  as its tab's agent to message other agents and use its storage bucket. They meet through `et_app_host`
  (`libs/dart-app-host`), an evolving interface that is not published or specified yet. Airscope is the first module.
- **Hub modules** are the modules a hub serves, run as they are, with no interface of their own: the app only shows
  what they say. The **WASI runner** runs a hub's WASI components on `et-ws-wasi-runner`, bridged from Rust by
  `app/native`. The **web runner** loads a hub's browser module in a WebView, as if from the hub's own page.

## Direction

Compiling app modules in is a stopgap. It lets the functionality settle before any interface is fixed. The goal is
that every module is loaded from a hub as one of the other three kinds: WASI, web or pyo3. New WASI interfaces would
give modules the device's sensors, such as Bluetooth and Wi-Fi scanning, and a custom WASI interface would let a module
present a limited UX in the app. A module such as Airscope then stops being Dart compiled into the app and becomes a
hub module like any other.

Another project does not need to wait for those interfaces. It can write its own app modules as Flutter packages against
`et_app_host`, and build its own app from this one, with a `main.dart` that lists its modules as `app/lib/main.dart`
lists Airscope. It would take `app` and `libs/dart-app-host` as git or path dependencies. Neither package is published
and neither has a stable API, so such an app pins a commit and expects to follow changes.

## Status

The home page lists the app modules and the hub modules screen. On the hub modules screen a module is run against a
hub's websocket URL, on either runner, and each run shows its state and every line it produces.

The WASI runner is built for macOS, iOS, Android, Linux on x64 and arm64, and Windows on x64. It carries WASI Preview
2, the `et:ws-wasi` world and Wasm 1.0 core modules, but not `wasi:nn`, `wasi:webgpu` or the serial ports. A module's
log, including its `wasi:logging` calls, and its standard output and error reach the app. Elsewhere the run says the
runner is not built for the platform.

iOS lets no app map memory executable, so on iOS Wasmtime compiles a component to its Pulley bytecode and interprets
it, which is slower than the native code it runs elsewhere. It has been run in the iOS Simulator, not yet on a device.

The web runner uses the platform's WebView: WKWebView on macOS and iOS, the system WebView on Android, WebView2 on
Windows through `webview_win_floating`, and WebKitGTK on Linux through `webview_plus`. A module gets only the web APIs
that browser engine has. Its `console` and its output area are shown. On Windows the WebView is drawn over the app's
window rather than inside it, so nothing in the module's own tab can cover its output area; in a hidden tab the area
is moved out of the window, and the module runs on. On Linux it sits under the app's view, which leaves a hole where
it shows, and in a hidden tab it is hidden while the module runs on.

The module picker lists what the hub offers each runner: every workflow module the hub lists whose `package.json`
names a `.wasm` main for the WASI runner, or a `.js` one for the web runner. A name the hub does not list can still be
typed in.

On Linux, Airscope listens through BlueZ, which asks an app for no permission. When the adapter is off, the app
switches it on when asked, unless the radio is blocked, which only the desktop's own Bluetooth settings can lift.

## Running it

The Flutter SDK, Google's Android CLI, a JDK and every app task live in the opt-in `app` mise env, so the repo's
everyday tooling never installs them. With Xcode installed for the Apple targets:

```sh
mise -E app install
mise -E app run app-test
mise -E app run app-run-macos
mise -E app run app-run-ios
```

To try the hub modules, start a hub with `mise run ws-server` and the modules built, then run
`@edge-toolkit/et-ws-wasi-math1` on the WASI runner and `@edge-toolkit/et-ws-math1-sender` on the web runner. The
sender stores the canonical input and broadcasts a pointer to it; the twin picks it up, trains, and stores its output.

`app-run-macos` starts the app through LaunchServices and attaches to it, rather than using `flutter run`: macOS would
otherwise hold the terminal responsible for the app's Bluetooth use and kill the app when the terminal declares none.
`app-run-ios` boots the default iOS Simulator first; the Simulator has no Bluetooth.

On Windows:

```sh
mise -E app,msvc install
mise -E app run app-build-windows
mise -E app run app-run-windows
```

Flutter builds a Windows app only through Visual Studio, so these tasks give it a stand-in, `et-int-mise-vswhere`, made
of the portable MSVC and Windows SDK that the `msvc` env stages and mise's CMake and Ninja. The plugins' NuGet
packages are fetched as the app is first configured. Flutter links each plugin into the Windows project as a symlink,
which Windows allows only an administrator or a machine in Developer Mode, so the stand-in links them as junctions
instead; the one Flutter command after the plugins change still tries to make symlinks first, so on such a machine a
`pub get` run outside these tasks then fails once, and the next run passes.

On Linux, the GTK 3 and WebKitGTK 4.1 development packages come from the system's package manager, apt or dnf,
through the app env's bootstrap packages, which may ask for `sudo`:

```sh
mise -E app install
mise -E app bootstrap packages apply --yes
mise -E app run app-build-linux
mise -E app run app-run-linux
```

The app can start hub modules as it launches, each in a tab of its own: `--hub` names the hub, and each `--wasi` or
`--web` a module to start on that runner, in order. The Linux and Windows apps take them on their command line, and
`flutter run --dart-entrypoint-args` passes them on every platform:

```sh
app/build/linux/x64/debug/bundle/et_app --wasi @edge-toolkit/et-ws-wasi-math1 --web @edge-toolkit/et-ws-math1-sender
```

For Android, `app-android-sdk` installs the SDK packages and emulator into the SDK's default location, accepting the
Android SDK licence. `app-android-emulator` creates a `medium_phone` emulator on first use, fetching a system image for
the host's architecture, then starts it, and `app-run-android` runs the app on it. `app-build-android` and
`app-build-ios` build the app without running it, the iOS one unsigned. From the emulator the host's hub is at
`ws://10.0.2.2:8080/ws`.

On Android 12 and later the app asks for Bluetooth scan and connect, not location, and promises not to derive location
from scanning, so Android leaves out some beacons from what Airscope hears. Hearing those too needs the location
permission, which the app does not ask for.

On iOS and macOS, App Transport Security lets the web runner reach a hub over plain `ws://` by IP address, a `.local`
name or an unqualified one; a hub reached by a fully qualified name needs `wss://`. The exception is not limited to
private addresses, so a hub at a public IP address is also reached unencrypted over `ws://`. iOS asks the first time
the app reaches the local network.

## Layout

```text
app/
  lib/main.dart            the app: its host, its modules, its runners
  lib/src/platform_host.dart  the AppHost a real device lends: universal_ble, settings pages, Android prompts
  lib/src/hub_client.dart     the hub lent to app modules, over dart:io's websocket and HTTP clients
  lib/src/wasi_native.dart    the FFI binding to app/native
  lib/src/web_runner.dart     the WebView page that runs a browser module
  hook/build.dart          builds app/native with cargo and bundles it
  native/                  et-int-app-native: et-ws-wasi-runner over a C ABI
libs/dart-app-host/        et_app_host, the interface between the app and its modules
modules/app/airscope/      the Airscope module
```

## Next

- Airscope watch rules: a local alert when a signature or a user pattern shows up, rate-limited and mutable.
- Windows on Arm: the WASI bridge for `aarch64`, which the build hook does not build yet.

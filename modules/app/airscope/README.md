# Airscope

Airscope passively observes the Wi-Fi and Bluetooth LE broadcasts around a device and shows which devices are nearby,
how strong their signal is, and who probably made them. It only listens: it never connects to, probes or disrupts a
device. A match is a clue, not proof of what a device is or who owns it, and silence does not prove a device is absent.

The product it is modelled on is SOPHIA from [detecx.io](https://detecx.io), an Android-only app for the same job.
Airscope is a module of the Edge Toolkit app (`app/`), written in Dart with Flutter, so one codebase targets Android,
iOS, macOS and Windows. The app owns the radios and their permissions and lends them through `et_app_host`; Airscope
owns the screens.

## Status

Airscope scans for Bluetooth LE advertisements and lists every device it hears, strongest first, with its advertised
name, its manufacturer from the Bluetooth SIG company identifier, its signal strength and how often it has been heard.
A device not heard for two minutes drops off the list. Wi-Fi is not scanned yet. The app runs on macOS, iOS and
Android; scanning has been seen working on macOS, while the iOS Simulator has no Bluetooth at all, so iOS scanning
needs a real iPhone. The Android emulator's virtual Bluetooth advertises nothing by default, so a scan there runs but
lists no devices.

Nothing is asked of the system until Allow Bluetooth or Start scanning is pressed. A card then says where access
stands and offers the one thing the app can do about it on that platform: on macOS the Privacy & Security or
Bluetooth settings page, on iOS the app's own settings page, and on Android asking again or asking the system to switch
Bluetooth on. Permissions belong to the app, so the card names the app, not Airscope, as the one to allow.

`mise -E app run app-test` runs its tests with the app's; the app's README says how to run the app.

## Layout

```text
lib/airscope.dart         AirscopeModule, the module the app lists
lib/src/scan_controller.dart  runs the host's radio and folds what it hears into a DeviceTracker
lib/src/live_screen.dart  the live list and the access card
lib/src/access_help.dart  what the card says on each platform
lib/src/tracker.dart      TrackedDevice and DeviceTracker
lib/src/vendors.dart      vendor lookup
```

```text
AirscopeModule
  ScanController (ChangeNotifier): runs one source, folds it into a DeviceTracker
    DeviceTracker, vendor lookup, signature matcher, rule engine, exporters
  ObservationSource, lent by the app through AppHost
    BleSource           universal_ble, every platform                      [done]
    WifiAndroidSource   wifi_scan                                          [planned]
    WifiWindowsSource   wlanapi through package:win32 FFI                  [planned]
    WifiMacosSource     CoreWLAN through ffigen Objective-C bindings       [planned]
    ReplaySource        plays a recording back, for tests and demos        [done]
```

The sources live in the app, since each needs a platform API and its permission; everything else is tested here
through `ReplaySource` and fakes, with no radio.

## What each platform can observe

| Capability              | Android            | iOS          | macOS               | Windows   |
| ----------------------- | ------------------ | ------------ | ------------------- | --------- |
| BLE advertisements      | yes, real MAC      | yes, UUID    | yes, UUID           | real MAC  |
| Manufacturer data, UUID | yes                | yes          | yes                 | yes       |
| Nearby Wi-Fi            | yes, throttled     | no API       | yes, needs Location | yes       |
| Background scanning     | foreground service | very limited | while running       | yes, tray |

On iOS and macOS CoreBluetooth hides the real MAC address behind a UUID that is stable only for one app on one device,
so identities cannot be compared across machines. iOS has no public API for nearby Wi-Fi at all, so the iOS app is
BLE-only. On macOS 14 and later CoreWLAN returns no SSID or BSSID until the app holds Location authorization; the app
must say so rather than list nameless networks. Android throttles Wi-Fi scans in the foreground, which bounds how
fresh the Wi-Fi view can be.

## Packages

- [universal_ble](https://pub.dev/packages/universal_ble) -- BLE scanning on Android, iOS, macOS, Windows, Linux and
  web; scans can filter on company identifier or payload prefix.
- `wifi_scan` -- Wi-Fi scanning on Android.
- [layrz_wifi](https://pub.dev/packages/layrz_wifi) -- the first candidate for Windows and macOS Wi-Fi (BSSID, signal,
  security, via `wlanapi.dll` and CoreWLAN); if it falls short, [win32](https://pub.dev/packages/win32)'s `wlanapi`
  bindings (call `WlanScan` before `WlanGetNetworkBssList`) and `ffigen` bindings to CoreWLAN.
- [dart_opendroneid](https://pub.dev/packages/dart_opendroneid) -- a pure-Dart ASTM F3411 Remote ID parser for drone
  broadcasts; its licence must be checked first.
- `drift` for sessions and rules, `fl_chart` for signal history, `flutter_local_notifications` for alerts,
  `tray_manager` for the Windows tray and macOS menu bar, `permission_handler`, `path_provider`, `share_plus`.
- `edge_toolkit` and `et_ws` from this repo for the optional hub link.

The vendor tables are generated, not fetched: a task turns the IEEE OUI registry and the Bluetooth SIG assigned numbers
into Dart tables in this module. Until it exists, `vendors.dart` holds a short hand-written starter set.

## Screens

1. **Live** -- every device, strongest first, with vendor and signature badges and a filter; a device opens to its
   signal history and raw advertisement. The first slice has the list.
2. **Radar** -- devices placed by signal strength only; it claims no direction or distance.
3. **Rules** -- watch rules to create, edit and mute, and their alert history.
4. **Sessions** -- past scans, exported as CSV, JSON or a Markdown debrief meant for an AI to read.
5. **Settings** -- Safe Mode, which hides MACs and SSIDs on screen (it is not encryption), the scan interval, and the
   hub link.

## Signatures and rules

A signature is data, not code: a YAML or JSON entry matching on company identifier, service UUID, OUI, SSID pattern or
a masked advertisement byte pattern. The first set covers drone Remote ID (broadcast over BLE and Wi-Fi beacons), Apple
Find My and AirTag, Tile, Samsung SmartTag, and common camera and IoT vendor OUIs. A watch rule matches the live stream
against a signature or a user pattern, such as a drone's network name, and raises a local alert, rate-limited and
mutable.

## Edge Toolkit link

Off by default, so Airscope stays offline-first. When on, Airscope reports what it sees through the hub the app lends
it -- its websocket as an agent, as `et-client-event` CloudEvents built by `edge_toolkit` -- and uploads finished
sessions to its agent storage, where several devices' observations can be compared.

## Phases

0. **Scaffold** -- the `app` mise env with Flutter, the module in the Edge Toolkit app, the macOS runner and the
   tasks. Done.
1. **BLE everywhere** -- the live list and its permission flow on macOS, iOS and Android (done), then Windows. Android
   12 and later scan with `BLUETOOTH_SCAN` marked `neverForLocation`; Android 11 and earlier also need Location.
2. **Wi-Fi** -- Android, Windows and macOS sources, with capability flags so the UI hides Wi-Fi on iOS.
3. **Persistence and sessions** -- drift storage, recording into the replay format, and the exports.
4. **Signatures and rules** -- the generated vendor tables, Remote ID first, then the trackers, then alerts.
5. **Background scanning** -- an Android foreground service, Windows tray and macOS menu-bar modes, what iOS allows.
6. **Hub link** -- registration, events and session upload through `et_ws` and `edge_toolkit`.
7. **Release** -- Play Store (with the declaration for the Location permission scanning needs), App Store and Mac App
   Store or a notarized Developer ID DMG (one Apple developer account covers both), and an MSIX for Windows.

## Risks

- iOS will always do less than the others. It may be best as a BLE scanner and a viewer of sessions recorded
  elsewhere.
- Store review: describe the app as wireless awareness, never as detecting police or surveillance, and keep it strictly
  passive -- no active probing, no deauthentication, no connections.
- CI: iOS and macOS builds need a macOS runner and signing secrets, Windows needs the Visual Studio C++ tools, and the
  Flutter SDK is 2 GB. The `app` env keeps all of it out of the existing lanes until a lane of its own is added.
- The scanner adapters need real radios. Logic stays in this module, tested through `ReplaySource`; the adapters
  stay thin and are checked on devices.
- CoreWLAN scans take seconds and pause while the Mac is busy on Wi-Fi, so the macOS scan interval cannot match
  Windows'.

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
A device not heard for two minutes drops off the list. Wi-Fi is not scanned yet. The app runs on macOS, iOS, Android
and Windows; scanning has been seen working on macOS, while the iOS Simulator has no Bluetooth at all, so iOS scanning
needs a real iPhone. The Android emulator's virtual Bluetooth advertises nothing by default, so a scan there runs but
lists no devices. On Windows the app has been seen to find the radio and report it switched off, and a scan has yet to
be tried with it on.

Nothing is asked of the system until Allow Bluetooth or Start scanning is pressed. A card then says where access
stands and offers the one thing the app can do about it on that platform: on macOS and Windows the privacy or Bluetooth
settings page, on iOS the app's own settings page, and on Android asking again or asking the system to switch Bluetooth
on. Permissions belong to the app, so the card names the app, not Airscope, as the one to allow. Windows has no
permission of the app's own to ask for, so there Allow Bluetooth goes straight to the radio.

`mise -E app run app-test` runs its tests with the app's; the app's README says how to run the app.

## Layout

```text
lib/airscope.dart         AirscopeModule, the module the app lists
lib/src/scan_controller.dart  runs the host's radio, folds what it hears into a DeviceTracker, records each scan
lib/src/live_screen.dart  the live list, the access card and the hub switch
lib/src/hub_link.dart     HubLink: shares the device list through the hub, keeps what other agents share
lib/src/session.dart      ScanSession, one scan as recorded, and its stored form
lib/src/access_help.dart  what the card says on each platform
lib/src/tracker.dart      TrackedDevice and DeviceTracker
lib/src/vendors.dart      vendor lookup
lib/src/bluetooth_companies.dart  the SIG's company identifiers, generated
lib/src/signatures.dart   Signature, its clues, and the SignatureSet a tracker matches against
assets/signatures.yaml    the signatures Airscope ships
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

| Capability              | Android            | iOS          | macOS               | Windows       |
| ----------------------- | ------------------ | ------------ | ------------------- | ------------- |
| BLE advertisements      | yes, real MAC      | yes, UUID    | yes, UUID           | yes, real MAC |
| Manufacturer data, UUID | yes                | yes          | yes                 | yes           |
| Nearby Wi-Fi            | yes, throttled     | no API       | yes, needs Location | yes           |
| Background scanning     | foreground service | very limited | while running       | yes, tray     |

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

The vendor tables are generated, not fetched at run time. `bluetooth_companies.dart` holds every company identifier in
the Bluetooth SIG assigned numbers, written by `mise -E app run gen:airscope-vendors` from a pinned commit of the
SIG's list. The IEEE OUI registry, which names the makers of Wi-Fi devices, is still to come.

## Screens

1. **Live** -- every device, strongest first, with vendor and signature badges and a filter; a device opens to its
   signal history and raw advertisement. The first slice has the list.
2. **Radar** -- devices placed by signal strength only; it claims no direction or distance.
3. **Rules** -- watch rules to create, edit and mute, and their alert history.
4. **Sessions** -- past scans, exported as CSV, JSON or a Markdown debrief meant for an AI to read.
5. **Settings** -- Safe Mode, which hides MACs and SSIDs on screen (it is not encryption), the scan interval, and the
   hub link.

## Signatures and rules

A signature is data, not code: an entry in `assets/signatures.yaml` naming a kind of device and the clues, any one of
which gives it away. A clue is a service UUID, or manufacturer data from one company, or service data for one service,
either of which may have to start with given bytes under a mask. The live list puts each signature a device has matched
ahead of its makers, and a drone or tracker icon in place of the radio's.

The set recognises drones broadcasting ASTM F3411 Remote ID over BLE, and trackers on Apple's Find My network, Google's
Find My Device network, Samsung's SmartTag network and Tile's. Remote ID over Wi-Fi beacons waits for the Wi-Fi source,
and camera and IoT vendor OUIs for the OUI table. Still to come: watch rules, which match the live stream against a
signature or a user pattern, such as a drone's network name, and raise a local alert, rate-limited and mutable.

## Edge Toolkit link

Off by default, so Airscope stays offline-first. The Share with the hub switch joins the hub the app lends it, as its
tab's agent. While it scans, it broadcasts every 10 seconds the devices it hears, each with its identity, radio, latest
signal strength, name and company identifiers. Each list is sent as an `et.airscope.devices` CloudEvent built by
`edge_toolkit`. It lists what every other Airscope agent broadcasts below its own devices, and forgets an agent that
has been quiet for two minutes. Turning the switch off leaves the hub, and nothing heard leaves the device while it is
off. On iOS and macOS the identities are per-app UUIDs, so the same device heard by two Macs shows under two
identities.

Each scan, from Start scanning to its stop, is recorded as a session: every observation in the order heard, up to
100,000, with a count of any past that. When a scan that heard something stops while the link is on, its session is
stored in the agent's own bucket as `airscope-session-<start in UTC>-<random id>.json`, where any other agent can fetch
it to compare what several devices heard. Sessions are kept only in memory, and a scan stopped while the link is off is
not stored.

## Phases

0. **Scaffold** -- the `app` mise env with Flutter, the module in the Edge Toolkit app, the macOS runner and the
   tasks. Done.
1. **BLE everywhere** -- the live list and its permission flow on macOS, iOS, Android and Windows (done). Android 12
   and later scan with `BLUETOOTH_SCAN` marked `neverForLocation`; Android 11 and earlier also need Location.
2. **Wi-Fi** -- Android, Windows and macOS sources, with capability flags so the UI hides Wi-Fi on iOS.
3. **Persistence and sessions** -- recording each scan in the replay format (done), drift storage, and the exports.
4. **Signatures and rules** -- the generated Bluetooth vendor table, and BLE Remote ID and tracker signatures (done),
   then the OUI table, then watch rules and alerts.
5. **Background scanning** -- an Android foreground service, Windows tray and macOS menu-bar modes, what iOS allows.
6. **Hub link** -- joining the hub, sharing the device list with other agents, and storing each session. Done.
7. **Release** -- Play Store (with the declaration for the Location permission scanning needs), App Store and Mac App
   Store or a notarized Developer ID DMG (one Apple developer account covers both), and an MSIX for Windows.

## Risks

- iOS will always do less than the others. It may be best as a BLE scanner and a viewer of sessions recorded
  elsewhere.
- Store review: describe the app as wireless awareness, never as detecting police or surveillance, and keep it strictly
  passive -- no active probing, no deauthentication, no connections.
- CI runs the Dart tests on Linux and Windows, and lints the app and builds it for Android, iOS, macOS and Windows when
  a change touches it, but never runs the app. The iOS build is unsigned; one a device can install needs signing
  secrets. The Flutter SDK is 2 GB, so the `app` env stays out of every other lane.
- The scanner adapters need real radios. Logic stays in this module, tested through `ReplaySource`; the adapters
  stay thin and are checked on devices.
- CoreWLAN scans take seconds and pause while the Mac is busy on Wi-Fi, so the macOS scan interval cannot match
  Windows'.

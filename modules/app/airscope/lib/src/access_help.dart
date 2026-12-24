/// What Airscope tells a person about Bluetooth access on each platform.
library;

import 'package:et_app_host/et_app_host.dart';

/// What the access card says about [access] on [platform] for the app named [app], and its button's label.
///
/// The button asks the host to help. The action is empty where nothing in the app can help. Permissions belong to the
/// app, not to Airscope, so the system's settings list them under [app].
({String message, String action}) accessHelp(
  HostPlatform platform,
  SourceAccess access, {
  required String app,
}) => switch ((platform, access)) {
  // Android 12 and later call the permission Nearby devices; Android 11 and earlier scan under Location.
  (HostPlatform.android, SourceAccess.unknown) => (
    message:
        'Airscope needs permission to listen for Bluetooth devices around '
        'you, which Android asks for as Nearby devices, or Location on '
        'older versions.',
    action: 'Allow Bluetooth',
  ),
  (HostPlatform.ios, SourceAccess.unknown) => (
    message:
        'Airscope needs Bluetooth access to listen for nearby devices. '
        'iOS asks once.',
    action: 'Allow Bluetooth',
  ),
  (HostPlatform.macos, SourceAccess.unknown) => (
    message:
        'Airscope needs Bluetooth access to listen for nearby devices. '
        'macOS asks once.',
    action: 'Allow Bluetooth',
  ),
  (
    HostPlatform.windows || HostPlatform.linux || HostPlatform.other,
    SourceAccess.unknown,
  ) =>
    (
      message: 'Airscope needs Bluetooth access to listen for nearby devices.',
      action: 'Allow Bluetooth',
    ),
  (_, SourceAccess.granted) => (
    message: 'Bluetooth is on and Airscope may use it.',
    action: '',
  ),
  (HostPlatform.macos, SourceAccess.denied) => (
    message:
        'Bluetooth access was refused. Turn on $app under Privacy & '
        'Security, Bluetooth, then come back.',
    action: 'Open Privacy settings',
  ),
  (HostPlatform.ios, SourceAccess.denied) => (
    message:
        "Bluetooth access was refused. Turn on Bluetooth in $app's "
        'settings, then come back.',
    action: 'Open Settings',
  ),
  (HostPlatform.android, SourceAccess.denied) => (
    message:
        'Bluetooth permission was refused. If Android no longer asks, allow '
        'Nearby devices, or Location on older versions, under Settings, '
        'Apps, $app, Permissions.',
    action: 'Ask again',
  ),
  // Windows asks a desktop app nothing; it refuses every app the radios while its privacy switch is off.
  (HostPlatform.windows, SourceAccess.denied) => (
    message:
        'Bluetooth access was refused. Turn on letting apps control device '
        'radios under Privacy & security, Radios, then come back.',
    action: 'Open Privacy settings',
  ),
  // BlueZ asks nothing of an app, so on Linux a refusal comes from the system's own policy, which the app cannot open.
  (HostPlatform.linux || HostPlatform.other, SourceAccess.denied) => (
    message: 'Bluetooth access was refused.',
    action: '',
  ),
  (HostPlatform.macos || HostPlatform.windows, SourceAccess.off) => (
    message: 'Bluetooth is switched off.',
    action: 'Open Bluetooth settings',
  ),
  (HostPlatform.android, SourceAccess.off) => (
    message: 'Bluetooth is switched off.',
    action: 'Turn on Bluetooth',
  ),
  // BlueZ switches the adapter on when the app asks, unless the radio is blocked, which only the desktop can lift.
  (HostPlatform.linux, SourceAccess.off) => (
    message:
        'Bluetooth is switched off. If it stays off, turn it on in the '
        "desktop's Bluetooth settings.",
    action: 'Turn on Bluetooth',
  ),
  (HostPlatform.ios, SourceAccess.off) => (
    message:
        'Bluetooth is switched off. Turn it on in Control Centre or '
        'Settings.',
    action: '',
  ),
  (HostPlatform.other, SourceAccess.off) => (
    message: 'Bluetooth is switched off.',
    action: '',
  ),
  (_, SourceAccess.unsupported) => (
    message: 'This device has no Bluetooth LE radio Airscope can use.',
    action: '',
  ),
};

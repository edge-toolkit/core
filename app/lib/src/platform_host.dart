/// The host the app lends its modules on a real device.
library;

import 'dart:io';

import 'package:et_app_host/et_app_host.dart';
import 'package:universal_ble/universal_ble.dart';
import 'package:url_launcher/url_launcher.dart';

import 'ble_source.dart';
import 'home.dart';
import 'hub_client.dart';
import 'shared_source.dart';

/// The platform this build is running on.
HostPlatform get currentPlatform => Platform.isAndroid
    ? HostPlatform.android
    : Platform.isIOS
    ? HostPlatform.ios
    : Platform.isMacOS
    ? HostPlatform.macos
    : Platform.isWindows
    ? HostPlatform.windows
    : HostPlatform.other;

/// The settings page that can fix [access] to a radio on [platform], or `null` when no page can help.
///
/// After a refusal macOS and iOS never show the permission prompt again, so their settings are the only way back.
/// iOS offers no public link to its Bluetooth switch, only to the app's own page. Windows never asks a desktop app, so
/// a refusal there is its switch letting apps control the device's radios.
Uri? settingsPage(HostPlatform platform, SourceAccess access) => switch ((
  platform,
  access,
)) {
  (HostPlatform.macos, SourceAccess.denied) => Uri.parse(
    'x-apple.systempreferences:com.apple.preference.security?Privacy_Bluetooth',
  ),
  (HostPlatform.macos, SourceAccess.off) => Uri.parse(
    'x-apple.systempreferences:com.apple.BluetoothSettings',
  ),
  (HostPlatform.ios, SourceAccess.denied) => Uri.parse('app-settings:'),
  (HostPlatform.windows, SourceAccess.denied) => Uri.parse(
    'ms-settings:privacy-radios',
  ),
  (HostPlatform.windows, SourceAccess.off) => Uri.parse(
    'ms-settings:bluetooth',
  ),
  _ => null,
};

/// The device's own hardware and settings, lent to the module in one tab as the agent [agentId].
final class PlatformHost implements AppHost {
  /// The host for the platform this build runs on, lending [ble] and the hub at [hubUrl] to the agent [agentId].
  PlatformHost({required this.agentId, required this.ble, required this.hubUrl})
    : platform = currentPlatform;

  /// The websocket URL of the hub the module joins.
  final String hubUrl;

  @override
  final HostPlatform platform;

  @override
  final String agentId;

  @override
  String get appName => 'Edge Toolkit';

  @override
  final ObservationSource ble;

  /// The hub at [hubUrl]; it holds no connection until the module joins.
  @override
  Hub get hub => SocketHub(hubUrl, agentId);

  /// A host for each tab, each with its own lease on the device's one Bluetooth LE radio.
  static HostFor forTabs() => forTabsOf(BleSource());

  /// A host for each tab, each with its own lease on [radio].
  static HostFor forTabsOf(ObservationSource radio) {
    final shared = SharedSource(radio);
    return (agentId, hubUrl) =>
        PlatformHost(agentId: agentId, ble: shared.lease(), hubUrl: hubUrl);
  }

  /// Opens the settings page that can help, except on Android.
  ///
  /// Android has no settings link url_launcher can open, so there it asks again, or asks the system to switch the radio
  /// on.
  @override
  Future<void> fixAccess(RadioKind radio, SourceAccess access) async {
    if (platform == HostPlatform.android) {
      switch (access) {
        case SourceAccess.denied:
          // Through the source, which takes a second refusal as an answer rather than letting it escape as an
          // error, and announces the answer on its access changes, which is how the tab hears it.
          await ble.requestAccess();
        case SourceAccess.off:
          await UniversalBle.enableBluetooth();
        case SourceAccess.unknown ||
            SourceAccess.granted ||
            SourceAccess.unsupported:
          break;
      }
      return;
    }
    final page = settingsPage(platform, access);
    if (page != null) {
      await launchUrl(page);
    }
  }
}

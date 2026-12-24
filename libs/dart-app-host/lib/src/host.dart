/// What the app hosts for its modules: the platform, and the hardware it lends them.
library;

import 'hub.dart';
import 'observation.dart';
import 'source.dart';

/// The platforms whose permission flows differ.
enum HostPlatform {
  /// Android, on a phone or tablet.
  android,

  /// iOS and iPadOS.
  ios,

  /// macOS.
  macos,

  /// Windows.
  windows,

  /// Linux, on a desktop whose Bluetooth is BlueZ.
  linux,

  /// A platform the host has no permission flow for yet.
  other,
}

/// The services the app lends every module.
///
/// The host owns the hardware and the system around it, such as permissions and settings pages; a module asks the
/// host for what it needs and draws its own screens.
abstract interface class AppHost {
  /// The platform the app is running on, for wording that differs between platforms.
  HostPlatform get platform;

  /// The app's name as the system shows it, in permission prompts and settings pages.
  String get appName;

  /// The agent this module is to a hub, unique to the tab it runs in.
  String get agentId;

  /// The device's Bluetooth LE radio, as a source of advertisements heard nearby.
  ObservationSource get ble;

  /// The hub the user pointed the app at, which the module joins as [agentId].
  Hub get hub;

  /// Do what can help when [radio] has [access]: open a settings page, ask the system again, or nothing.
  Future<void> fixAccess(RadioKind radio, SourceAccess access);
}

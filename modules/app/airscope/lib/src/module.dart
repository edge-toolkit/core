/// Airscope as a module of the app.
library;

import 'package:et_app_host/et_app_host.dart';
import 'package:material_ui/material_ui.dart';

import 'live_screen.dart';
import 'scan_controller.dart';

/// Passive Bluetooth LE awareness: every device heard nearby, strongest first, with who probably made it.
final class AirscopeModule implements AppModule {
  /// The Airscope module.
  const AirscopeModule();

  @override
  String get id => 'airscope';

  @override
  String get title => 'Airscope';

  @override
  String get description =>
      'Lists the Bluetooth LE devices broadcasting nearby.';

  @override
  IconData get icon => Icons.radar;

  @override
  Widget build(BuildContext context, AppHost host) => _AirscopeScreen(host);
}

/// Owns the scan for as long as the module is open, and stops it when the module is left.
class _AirscopeScreen extends StatefulWidget {
  const _AirscopeScreen(this.host);

  final AppHost host;

  @override
  State<_AirscopeScreen> createState() => _AirscopeScreenState();
}

class _AirscopeScreenState extends State<_AirscopeScreen> {
  late final ScanController _controller = ScanController(widget.host.ble);

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => LiveScreen(
    controller: _controller,
    platform: widget.host.platform,
    appName: widget.host.appName,
    fixAccess: (access) => widget.host.fixAccess(RadioKind.ble, access),
  );
}

/// The live list of devices heard nearby.
library;

import 'dart:async';

import 'package:et_app_host/et_app_host.dart';
import 'package:material_ui/material_ui.dart';

import 'access_help.dart';
import 'scan_controller.dart';
import 'tracker.dart';
import 'vendors.dart';

/// Shows Bluetooth access, the scan controls, and every device heard, strongest first.
class LiveScreen extends StatefulWidget {
  /// Show what [controller] hears, with the access wording for [platform] and [appName], fixing access through
  /// [fixAccess].
  const LiveScreen({
    required this.controller,
    required this.platform,
    required this.appName,
    required this.fixAccess,
    super.key,
  });

  /// The scan this screen shows and controls.
  final ScanController controller;

  /// The platform whose permission wording the screen uses.
  final HostPlatform platform;

  /// The app's name, which the system lists permissions under.
  final String appName;

  /// Asks the host to do what can help with a given access state.
  final Future<void> Function(SourceAccess) fixAccess;

  @override
  State<LiveScreen> createState() => _LiveScreenState();
}

class _LiveScreenState extends State<LiveScreen> {
  // Access is re-read on return to the app, which is where a person lands after changing it in System Settings. It is
  // read only once it has been asked for, since the read itself can raise the permission prompt.
  late final AppLifecycleListener _lifecycle;

  @override
  void initState() {
    super.initState();
    _lifecycle = AppLifecycleListener(
      onResume: () {
        if (widget.controller.access != SourceAccess.unknown) {
          unawaited(widget.controller.checkAccess());
        }
      },
    );
  }

  @override
  void dispose() {
    _lifecycle.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final controller = widget.controller;
    return ListenableBuilder(
      listenable: controller,
      builder: (context, _) {
        final devices = controller.devices;
        final canStart =
            controller.access == SourceAccess.granted ||
            controller.access == SourceAccess.unknown;
        return Scaffold(
          appBar: AppBar(title: const Text('Airscope')),
          body: Column(
            children: [
              _AccessCard(
                help: accessHelp(
                  widget.platform,
                  controller.access,
                  app: widget.appName,
                ),
                access: controller.access,
                onAllow: controller.requestAccess,
                onFix: () => widget.fixAccess(controller.access),
              ),
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: 16),
                child: Row(
                  children: [
                    FilledButton.icon(
                      icon: Icon(
                        controller.scanning ? Icons.stop : Icons.play_arrow,
                      ),
                      label: Text(
                        controller.scanning
                            ? 'Stop scanning'
                            : 'Start scanning',
                      ),
                      onPressed: controller.scanning
                          ? controller.stop
                          : (canStart ? controller.start : null),
                    ),
                    const SizedBox(width: 8),
                    TextButton(
                      onPressed: devices.isEmpty ? null : controller.clear,
                      child: const Text('Clear'),
                    ),
                    Expanded(
                      child: Text(
                        '${devices.length} nearby',
                        textAlign: TextAlign.end,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                  ],
                ),
              ),
              if (controller.error.isNotEmpty)
                MaterialBanner(
                  content: Text(controller.error),
                  actions: const [SizedBox.shrink()],
                ),
              const Divider(),
              Expanded(
                child: devices.isEmpty
                    ? Center(
                        child: Text(
                          controller.scanning
                              ? 'Listening...'
                              : 'Press Start scanning to listen for nearby '
                                    'devices.',
                        ),
                      )
                    : ListView.builder(
                        itemCount: devices.length,
                        itemBuilder: (context, index) =>
                            _DeviceTile(device: devices[index]),
                      ),
              ),
            ],
          ),
        );
      },
    );
  }
}

/// What the access state means for the person, and the one action that helps, if any.
class _AccessCard extends StatelessWidget {
  const _AccessCard({
    required this.help,
    required this.access,
    required this.onAllow,
    required this.onFix,
  });

  final ({String message, String action}) help;
  final SourceAccess access;
  final VoidCallback onAllow;
  final VoidCallback onFix;

  @override
  Widget build(BuildContext context) {
    final (:message, :action) = help;
    final icon = switch (access) {
      SourceAccess.unknown => Icons.bluetooth,
      SourceAccess.granted => Icons.bluetooth_connected,
      SourceAccess.denied ||
      SourceAccess.off ||
      SourceAccess.unsupported => Icons.bluetooth_disabled,
    };
    final VoidCallback? onPressed = action.isEmpty
        ? null
        : access == SourceAccess.unknown
        ? onAllow
        : onFix;
    return Card(
      margin: const EdgeInsets.all(16),
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Row(
          children: [
            Icon(icon),
            const SizedBox(width: 16),
            Expanded(child: Text(message)),
            if (onPressed != null)
              OutlinedButton(onPressed: onPressed, child: Text(action)),
          ],
        ),
      ),
    );
  }
}

class _DeviceTile extends StatelessWidget {
  const _DeviceTile({required this.device});

  final TrackedDevice device;

  @override
  Widget build(BuildContext context) {
    final vendors = device.companyIds.map(bluetoothCompanyName).join(', ');
    final title = device.name.isNotEmpty
        ? device.name
        : (vendors.isNotEmpty ? vendors : 'Unnamed');
    return ListTile(
      leading: Icon(
        device.radio == RadioKind.ble ? Icons.bluetooth : Icons.wifi,
      ),
      title: Text(title),
      subtitle: Text(
        [
          if (device.name.isNotEmpty && vendors.isNotEmpty) vendors,
          device.id,
        ].join(' -- '),
      ),
      trailing: Text(
        '${device.rssi} dBm\n${device.sightings}x',
        textAlign: TextAlign.end,
      ),
    );
  }
}

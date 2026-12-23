/// The live list of devices heard nearby.
library;

import 'dart:async';

import 'package:et_app_host/et_app_host.dart';
import 'package:material_ui/material_ui.dart';

import 'access_help.dart';
import 'hub_link.dart';
import 'scan_controller.dart';
import 'signatures.dart';
import 'tracker.dart';
import 'vendors.dart';

/// Shows Bluetooth access, the scan controls, and every device heard, strongest first.
class LiveScreen extends StatefulWidget {
  /// Show what [controller] hears and, given a [link], share it through the hub.
  ///
  /// The access wording is for [platform] and [appName], and access is fixed through [fixAccess].
  const LiveScreen({
    required this.controller,
    required this.platform,
    required this.appName,
    required this.fixAccess,
    this.link,
    super.key,
  });

  /// The scan this screen shows and controls.
  final ScanController controller;

  /// The hub link the screen turns on and off and shows other agents' devices from; none hides the hub entirely.
  final HubLink? link;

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
    final link = widget.link;
    return ListenableBuilder(
      listenable: Listenable.merge([controller, ?link]),
      builder: (context, _) {
        final devices = controller.devices;
        final peers = link?.peers ?? const <PeerReport>[];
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
              if (link != null) _HubSwitch(link: link),
              const Divider(),
              Expanded(
                child: devices.isEmpty && peers.isEmpty
                    ? Center(
                        child: Text(
                          controller.scanning
                              ? 'Listening...'
                              : 'Press Start scanning to listen for nearby '
                                    'devices.',
                        ),
                      )
                    : ListView.builder(
                        // This device's own list, then a heading and a row for each other agent, if there are any.
                        itemCount:
                            devices.length +
                            (peers.isEmpty ? 0 : 1 + peers.length),
                        itemBuilder: (context, index) {
                          if (index < devices.length) {
                            return _DeviceTile(device: devices[index]);
                          }
                          final peer = index - devices.length - 1;
                          return peer < 0
                              ? const ListTile(
                                  title: Text('Heard by other agents'),
                                  dense: true,
                                )
                              : _PeerTile(peer: peers[peer]);
                        },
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

/// Turns the hub link on and off, saying where it stands.
class _HubSwitch extends StatelessWidget {
  const _HubSwitch({required this.link});

  final HubLink link;

  @override
  Widget build(BuildContext context) {
    final state = link.error.isNotEmpty
        ? link.error
        : link.linking
        ? 'Joining ${link.hub.url}...'
        : link.linked
        ? [
            'Shared as ${link.agentId} through ${link.hub.url}',
            if (link.stored.isNotEmpty) 'last scan stored as ${link.stored}',
          ].join('; ')
        : 'Off: nothing heard leaves this device.';
    return SwitchListTile(
      title: const Text('Share with the hub'),
      subtitle: Text(state),
      value: link.linked || link.linking,
      onChanged: link.linking
          ? null
          : (on) => unawaited(on ? link.link() : link.unlink()),
    );
  }
}

/// What one other agent hears: how many devices, and the strongest.
class _PeerTile extends StatelessWidget {
  const _PeerTile({required this.peer});

  final PeerReport peer;

  @override
  Widget build(BuildContext context) {
    final strongest = peer.devices.firstOrNull;
    final count = peer.devices.length;
    final devices = '$count ${count == 1 ? 'device' : 'devices'}';
    return ListTile(
      leading: const Icon(Icons.hub),
      title: Text(peer.agentId),
      subtitle: Text(
        strongest == null
            ? devices
            : '$devices, strongest '
                  '${_label(strongest.name, strongest.companyIds)} '
                  'at ${strongest.rssi} dBm',
      ),
    );
  }
}

/// What to call a device: its advertised name, else its makers, else that it has no name.
String _label(String name, Iterable<int> companyIds) {
  if (name.isNotEmpty) {
    return name;
  }
  final vendors = companyIds.map(bluetoothCompanyName).join(', ');
  return vendors.isNotEmpty ? vendors : 'Unnamed';
}

class _DeviceTile extends StatelessWidget {
  const _DeviceTile({required this.device});

  final TrackedDevice device;

  @override
  Widget build(BuildContext context) {
    final vendors = device.companyIds.map(bluetoothCompanyName).join(', ');
    final title = _label(device.name, device.companyIds);
    return ListTile(
      leading: Icon(switch (device.signatures.firstOrNull?.kind) {
        SignatureKind.drone => Icons.flight,
        SignatureKind.tracker => Icons.location_searching,
        null => device.radio == RadioKind.ble ? Icons.bluetooth : Icons.wifi,
      }),
      title: Text(title),
      subtitle: Text(
        [
          for (final signature in device.signatures) signature.label,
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

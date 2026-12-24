/// The app's window: a Home tab that opens modules, and a tab for each module opened.
library;

import 'dart:async';

import 'package:et_app_host/et_app_host.dart';
import 'package:material_ui/material_ui.dart';

import 'hub_catalog.dart';
import 'launch_args.dart';
import 'runner_screen.dart';
import 'runs.dart';

/// Makes the host lent to an app module opened in a tab, as the agent [agentId] of the hub at [hubUrl].
typedef HostFor = AppHost Function(String agentId, String hubUrl);

/// One open tab: an app module on a host of its own, or a run of a hub module.
sealed class _Tab {
  String get label;
  IconData get icon;
}

final class _ModuleTab extends _Tab {
  _ModuleTab(this.module, this.host);

  final AppModule module;
  final AppHost host;

  @override
  String get label => module.title;

  @override
  IconData get icon => module.icon;
}

final class _RunTab extends _Tab {
  _RunTab(this.run);

  final ModuleRun run;

  @override
  String get label => run.module.split('/').last;

  @override
  IconData get icon =>
      run.kind == RunnerKind.wasi ? Icons.memory : Icons.language;
}

/// Opens app modules and hub modules, each in a tab of its own, as an agent of its own where its runner allows.
///
/// Every tab stays alive while another is shown, so modules keep running side by side.
class HomeScreen extends StatefulWidget {
  /// The window for [modules], each tab's host made by [hostFor], running hub modules with [runWasi] and [webRun].
  const HomeScreen({
    required this.appName,
    required this.modules,
    required this.hostFor,
    required this.runWasi,
    required this.webRun,
    this.agentIds = newAgentId,
    this.loadModules = fetchModuleCatalog,
    this.hubUrl = defaultHubUrl,
    this.autoStart = const [],
    super.key,
  });

  /// The hub the Home tab starts with.
  final String hubUrl;

  /// The hub modules started at launch, each in a tab of its own, on the hub [hubUrl].
  final List<AutoStart> autoStart;

  /// The app's name, the Home tab's title.
  final String appName;

  /// The modules compiled into the app.
  final List<AppModule> modules;

  /// The host lent to a module opened in a tab, as the agent it is given, of the hub the Home tab names.
  final HostFor hostFor;

  /// Runs a WASI module.
  final WasiRunner runWasi;

  /// Builds what runs a web module.
  final WebRunBuilder webRun;

  /// Makes the agent id each new tab is given.
  final String Function() agentIds;

  /// Reads the modules a hub offers each runner, for the Home tab to pick from.
  final CatalogLoader loadModules;

  @override
  State<HomeScreen> createState() => _HomeScreenState();
}

class _HomeScreenState extends State<HomeScreen> {
  final List<_Tab> _tabs = [];

  /// The hub the Home tab names, which app modules opened from now on join.
  late String _hubUrl = widget.hubUrl;

  /// The tab shown: 0 is Home, and tab `i` of [_tabs] is `i + 1`.
  int _shown = 0;

  @override
  void initState() {
    super.initState();
    for (final start in widget.autoStart) {
      _run(start.kind, _hubUrl, start.module);
    }
  }

  @override
  void dispose() {
    for (final tab in _tabs) {
      if (tab is _RunTab) {
        tab.run.dispose();
      }
    }
    super.dispose();
  }

  void _open(_Tab tab) => setState(() {
    _tabs.add(tab);
    _shown = _tabs.length;
  });

  void _close(_Tab tab) {
    setState(() {
      final index = _tabs.indexOf(tab) + 1;
      _tabs.remove(tab);
      if (_shown >= index) {
        _shown -= 1;
      }
    });
    if (tab is _RunTab) {
      // After the frame that drops its view, which listens to it until then.
      WidgetsBinding.instance.addPostFrameCallback((_) => tab.run.dispose());
    }
  }

  void _openModule(AppModule module) =>
      _open(_ModuleTab(module, widget.hostFor(widget.agentIds(), _hubUrl)));

  void _run(RunnerKind kind, String hubUrl, String module) {
    final run = ModuleRun(
      kind: kind,
      module: module,
      hubUrl: hubUrl,
      agentId: kind == RunnerKind.wasi ? widget.agentIds() : '',
    );
    _open(_RunTab(run));
    if (kind == RunnerKind.wasi) {
      // Future.sync, so a runner that throws at once, as on a platform the bridge is not built for, ends the run too.
      unawaited(
        Future<void>.sync(
          () => widget.runWasi(
            run.hubUrl,
            run.module,
            run.agentId,
            run.add,
            run.stopAsked,
          ),
        ).then((_) => run.end(), onError: (Object e) => run.end('$e')),
      );
    }
  }

  Widget _body(_Tab tab) => switch (tab) {
    _ModuleTab(:final module, :final host) => Builder(
      builder: (context) => module.build(context, host),
    ),
    _RunTab(:final run) => RunView(run: run, webRun: widget.webRun),
  };

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(
      title: Text(widget.appName),
      bottom: PreferredSize(
        preferredSize: const Size.fromHeight(48),
        child: SizedBox(
          height: 48,
          child: ListView(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.symmetric(horizontal: 8),
            children: [
              Padding(
                padding: const EdgeInsets.all(4),
                child: ChoiceChip(
                  avatar: const Icon(Icons.home),
                  label: const Text('Home'),
                  selected: _shown == 0,
                  onSelected: (_) => setState(() => _shown = 0),
                ),
              ),
              for (final (index, tab) in _tabs.indexed)
                Padding(
                  padding: const EdgeInsets.all(4),
                  child: InputChip(
                    avatar: Icon(tab.icon),
                    label: Text(tab.label),
                    selected: _shown == index + 1,
                    onSelected: (_) => setState(() => _shown = index + 1),
                    onDeleted: () => _close(tab),
                    deleteButtonTooltipMessage: 'Close',
                  ),
                ),
            ],
          ),
        ),
      ),
    ),
    body: IndexedStack(
      index: _shown,
      children: [
        _Launcher(
          modules: widget.modules,
          onOpen: _openModule,
          onRun: _run,
          hubUrl: _hubUrl,
          onHubChanged: (hubUrl) => _hubUrl = hubUrl,
          loadModules: widget.loadModules,
        ),
        for (final tab in _tabs)
          KeyedSubtree(key: ObjectKey(tab), child: _body(tab)),
      ],
    ),
  );
}

/// The Home tab: the app modules, and the form that runs a hub's module.
class _Launcher extends StatelessWidget {
  const _Launcher({
    required this.modules,
    required this.onOpen,
    required this.onRun,
    required this.hubUrl,
    required this.onHubChanged,
    required this.loadModules,
  });

  final List<AppModule> modules;
  final CatalogLoader loadModules;
  final void Function(AppModule module) onOpen;
  final void Function(RunnerKind kind, String hubUrl, String module) onRun;

  /// The hub Home keeps, which the form starts from each time the list builds it anew.
  final String hubUrl;
  final ValueChanged<String> onHubChanged;

  @override
  Widget build(BuildContext context) => ListView(
    children: [
      for (final module in modules)
        ListTile(
          leading: Icon(module.icon),
          title: Text(module.title),
          subtitle: Text(module.description),
          onTap: () => onOpen(module),
        ),
      const Divider(),
      const ListTile(
        leading: Icon(Icons.hub),
        title: Text('Hub modules'),
        subtitle: Text(
          'Runs a WASI or web module from an Edge Toolkit hub in a tab of its '
          'own. A WASI module joins as an agent id of its own; a web module '
          'gets one from the hub. App modules opened from now on join this '
          'hub too.',
        ),
      ),
      HubModuleForm(
        onRun: onRun,
        hubUrl: hubUrl,
        onHubChanged: onHubChanged,
        loadModules: loadModules,
      ),
    ],
  );
}

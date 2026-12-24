/// Starting a hub's modules, and the view of one running, on the WASI runner or in a WebView.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'hub_catalog.dart';
import 'runs.dart';

/// Runs a WASI module as an agent, reporting each line, and completes once it is over.
///
/// The module runs until it ends by itself or the last argument completes.
typedef WasiRunner = Future<void> Function(
  String hubUrl,
  String module,
  String agentId,
  void Function(RunStream stream, String line) onLine,
  Future<void> stop,
);

/// The widget that carries out a web run; it must stay in the tree while the run goes on.
typedef WebRunBuilder = Widget Function(ModuleRun run);

/// The modules each runner offers first, as the hub serves them.
const Map<RunnerKind, String> suggestedModules = {
  RunnerKind.wasi: '@edge-toolkit/et-ws-wasi-math1-sender',
  RunnerKind.web: '@edge-toolkit/et-ws-math1',
};

/// The hub the app starts with: one on the device itself, or reached through it.
const String defaultHubUrl = 'ws://127.0.0.1:8080/ws';

void _ignore(String _) {}

/// The hub, the runner and the module to run, and a button that hands them to [onRun].
///
/// The module is picked from those the hub offers the runner, read with [loadModules] when the form opens, when the hub
/// URL is submitted and when asked to refresh; a name the hub does not list can still be typed in.
class HubModuleForm extends StatefulWidget {
  /// A form starting at the hub [hubUrl].
  const HubModuleForm({
    required this.onRun,
    this.hubUrl = defaultHubUrl,
    this.onHubChanged = _ignore,
    this.loadModules = fetchModuleCatalog,
    super.key,
  });

  /// Reads the modules a hub offers each runner.
  final CatalogLoader loadModules;

  /// Called with what to run when Run is pressed.
  final void Function(RunnerKind kind, String hubUrl, String module) onRun;

  /// The hub the form starts with.
  final String hubUrl;

  /// Called with the hub URL each time it is edited, as app modules join that hub too.
  final ValueChanged<String> onHubChanged;

  @override
  State<HubModuleForm> createState() => _HubModuleFormState();
}

class _HubModuleFormState extends State<HubModuleForm> {
  late final TextEditingController _hub = TextEditingController(
    text: widget.hubUrl,
  );
  late final TextEditingController _module = TextEditingController(
    text: suggestedModules[RunnerKind.wasi],
  );
  RunnerKind _kind = RunnerKind.wasi;

  /// Why the hub URL cannot be run against, empty when it can.
  String _hubError = '';

  /// The modules the hub last listed, none until it has.
  ModuleCatalog _catalog = const {};

  /// What the form last heard about the hub's modules: being read, how many, or why they could not be.
  String _catalogNote = '';

  /// Counts the catalog reads begun, and edits to the hub, so only the answer for the hub in the form is kept.
  int _reads = 0;

  /// Whether the module was chosen, by picking or typing one, rather than left as the form's default.
  bool _chosen = false;

  /// Whether the form itself is setting the module, which is not a choice.
  bool _defaulting = false;

  /// The module field's text as last seen, since its controller also notifies when only the caret moves.
  String _moduleText = '';

  /// The module menu, which stays over whatever tab is shown until it is closed.
  ///
  /// It is drawn in the app's overlay rather than in the Home tab.
  final MenuController _menu = MenuController();

  @override
  void initState() {
    super.initState();
    _moduleText = _module.text;
    _module.addListener(() {
      if (_module.text != _moduleText) {
        _moduleText = _module.text;
        _chosen |= !_defaulting;
      }
    });
    _catalogNote = _readingNote();
    unawaited(_readCatalog());
  }

  String _readingNote() => 'Reading the modules ${_hub.text.trim()} offers...';

  /// Reads the hub's modules again, as the form shows.
  void _refresh() {
    setState(() => _catalogNote = _readingNote());
    unawaited(_readCatalog());
  }

  /// Drops what the form knew of the last hub's modules, and any read of them still going, once the hub is edited.
  void _hubEdited(String text) {
    widget.onHubChanged(text.trim());
    _reads += 1;
    setState(() {
      _catalog = const {};
      _catalogNote =
          'Press Enter or refresh to read the modules this hub offers.';
      _offerDefault();
    });
  }

  /// Puts the default module for the runner in the field, unless one was chosen.
  void _offerDefault() {
    if (_chosen) {
      return;
    }
    _defaulting = true;
    _module.text = _defaultFor(_kind);
    _defaulting = false;
  }

  /// Reads the modules the hub in the form offers, and picks one for the runner if none was chosen.
  Future<void> _readCatalog() async {
    final read = _reads += 1;
    final hub = _hub.text.trim();
    ModuleCatalog catalog;
    String note;
    try {
      catalog = await widget.loadModules(hub);
      final counts = [
        for (final kind in RunnerKind.values)
          '${catalog[kind]?.length ?? 0} ${kind.label}',
      ];
      note = 'The hub offers ${counts.join(' and ')} modules.';
    } on Exception catch (e) {
      catalog = const {};
      note = "Could not read the hub's modules: $e";
    }
    if (!mounted || read != _reads) {
      return;
    }
    setState(() {
      _catalog = catalog;
      _catalogNote = note;
      _offerDefault();
    });
  }

  /// The module the form offers [kind] until one is chosen.
  ///
  /// That is the suggested one where the hub has it or lists nothing, otherwise the first the hub lists.
  String _defaultFor(RunnerKind kind) {
    final suggested = suggestedModules[kind]!;
    final listed = _catalog[kind] ?? const [];
    return listed.isEmpty || listed.contains(suggested)
        ? suggested
        : listed.first;
  }

  /// Run what the form holds, or say why the hub URL will not do.
  void _run() {
    final hub = _hub.text.trim();
    final String why;
    try {
      why = httpBase(hub).host.isEmpty ? 'The hub URL needs a host.' : '';
    } on FormatException {
      setState(
        () => _hubError = 'The hub URL must start with ws:// or wss://.',
      );
      return;
    }
    setState(() => _hubError = why);
    if (why.isEmpty) {
      _menu.close();
      widget.onRun(_kind, hub, _module.text.trim());
    }
  }

  @override
  void dispose() {
    _hub.dispose();
    _module.dispose();
    super.dispose();
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (!Visibility.of(context)) {
      // After the frame, as closing the menu rebuilds the anchor in this one.
      WidgetsBinding.instance.addPostFrameCallback((_) => _menu.close());
    }
  }

  /// Switches to the runner [kind].
  ///
  /// A module the hub offers only the last runner is no choice for this one, so the field takes this runner's default;
  /// a name the hub lists for neither, typed by hand, is kept.
  void _choose(RunnerKind kind) {
    final module = _module.text.trim();
    final listed = _catalog[kind] ?? const <String>[];
    final listedBefore = _catalog[_kind] ?? const <String>[];
    setState(() {
      if (listedBefore.contains(module) && !listed.contains(module)) {
        _chosen = false;
      }
      _kind = kind;
      _offerDefault();
    });
  }

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.all(16),
    child: Column(
      children: [
        TextField(
          controller: _hub,
          onChanged: _hubEdited,
          onSubmitted: (_) => _refresh(),
          decoration: InputDecoration(
            labelText: 'Hub',
            errorText: _hubError.isEmpty ? null : _hubError,
            suffixIcon: IconButton(
              icon: const Icon(Icons.refresh),
              tooltip: "Read the hub's modules again",
              onPressed: _refresh,
            ),
          ),
        ),
        const SizedBox(height: 8),
        Row(
          children: [
            SegmentedButton<RunnerKind>(
              segments: [
                for (final kind in RunnerKind.values)
                  ButtonSegment(value: kind, label: Text(kind.label)),
              ],
              selected: {_kind},
              onSelectionChanged: (chosen) => _choose(chosen.single),
            ),
            const SizedBox(width: 16),
            Expanded(
              child: DropdownMenu<String>(
                // Keyed by runner, so switching runners shows that runner's list rather than the last one's.
                key: ValueKey(_kind),
                controller: _module,
                menuController: _menu,
                // A pick is a choice even of the module already shown, which leaves the text as it was.
                onSelected: (_) => _chosen = true,
                label: const Text('Module'),
                expandedInsets: EdgeInsets.zero,
                requestFocusOnTap: true,
                dropdownMenuEntries: [
                  for (final name in _catalog[_kind] ?? const <String>[])
                    DropdownMenuEntry(value: name, label: name),
                ],
              ),
            ),
            const SizedBox(width: 16),
            FilledButton.icon(
              icon: const Icon(Icons.play_arrow),
              label: const Text('Run'),
              onPressed: _run,
            ),
          ],
        ),
        Align(alignment: Alignment.centerLeft, child: Text(_catalogNote)),
      ],
    ),
  );
}

/// One run: its module, agent and state, the web view carrying it out if it is a web run, and its output.
class RunView extends StatelessWidget {
  /// Shows [run], building its web view with [webRun].
  const RunView({required this.run, required this.webRun, super.key});

  /// The run shown.
  final ModuleRun run;

  /// Builds the web view of a web run.
  final WebRunBuilder webRun;

  @override
  Widget build(BuildContext context) {
    final colours = Theme.of(context).colorScheme;
    return ListenableBuilder(
      listenable: run,
      // The web view sits above the scrolling log rather than in it, where scrolling it away would dispose it and
      // end the run.
      builder: (context, _) => Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                Icon(switch (run.state) {
                  RunState.running => Icons.hourglass_top,
                  RunState.finished => Icons.check_circle,
                  RunState.failed => Icons.error,
                }),
                const SizedBox(width: 8),
                Expanded(child: Text('${run.kind.label}: ${run.module}')),
                Text(switch (run.state) {
                  RunState.running => 'Running',
                  RunState.finished => 'Finished',
                  RunState.failed => 'Failed',
                }),
              ],
            ),
            Text(
              run.agentId.isEmpty
                  ? 'Agent: assigned by the hub'
                  : 'Agent: ${run.agentId}',
            ),
            if (run.kind == RunnerKind.web) webRun(run),
            if (run.error.isNotEmpty)
              Text(run.error, style: TextStyle(color: colours.error)),
            const Divider(),
            if (run.dropped > 0)
              Text('${run.dropped} earlier lines are no longer kept'),
            Expanded(child: _RunLog(run: run)),
          ],
        ),
      ),
    );
  }
}

/// [run]'s lines, newest first, built lazily so a long log costs only the lines on screen.
///
/// What a run says last is on screen without scrolling. A reader scrolled into older lines keeps their place: lines
/// that arrive meanwhile gather above the view, which takes them in again only once it is back at the top.
class _RunLog extends StatefulWidget {
  const _RunLog({required this.run});

  final ModuleRun run;

  @override
  State<_RunLog> createState() => _RunLogState();
}

class _RunLogState extends State<_RunLog> {
  final ScrollController _scroll = ScrollController();

  /// The sliver the view holds still: above it, the lines that arrived while the reader was away from the top.
  final Key _held = UniqueKey();

  /// How many lines the run had said when the view last took them all in, counting those since dropped.
  int _seen = 0;

  int get _said => widget.run.dropped + widget.run.lineCount;

  @override
  void initState() {
    super.initState();
    _seen = _said;
    widget.run.addListener(_onLines);
  }

  @override
  void dispose() {
    widget.run.removeListener(_onLines);
    _scroll.dispose();
    super.dispose();
  }

  void _onLines() {
    final atTop =
        !_scroll.hasClients ||
        _scroll.position.pixels <= _scroll.position.minScrollExtent;
    // Once every line the reader held is trimmed away there is no place left to keep, so the view returns to the top.
    final placeGone = _seen <= widget.run.dropped;
    if (!atTop && !placeGone) {
      return;
    }
    setState(() => _seen = _said);
    if (_scroll.hasClients && _scroll.position.pixels != 0) {
      _scroll.jumpTo(0);
    }
  }

  @override
  Widget build(BuildContext context) {
    final run = widget.run;
    final colours = Theme.of(context).colorScheme;
    Widget lineAt(int said) {
      final line = run.lineAt(said - run.dropped);
      return Text(
        line.text,
        style: TextStyle(
          fontFamily: 'monospace',
          fontSize: 12,
          color: line.stream == RunStream.stderr ? colours.error : null,
        ),
      );
    }

    final held = _seen > run.dropped ? _seen - run.dropped : 0;
    return CustomScrollView(
      controller: _scroll,
      center: _held,
      slivers: [
        // Laid out upward from the held sliver, so its first line is the oldest of the ones that arrived.
        SliverList.builder(
          itemCount: _said - run.dropped - held,
          itemBuilder: (context, index) => lineAt(run.dropped + held + index),
        ),
        SliverList.builder(
          key: _held,
          itemCount: held,
          itemBuilder: (context, index) =>
              lineAt(run.dropped + held - 1 - index),
        ),
      ],
    );
  }
}

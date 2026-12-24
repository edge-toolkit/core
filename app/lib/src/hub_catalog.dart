/// The modules a hub offers each runner, read from its module listing and each module's `package.json`.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'runs.dart';

/// The modules a hub offers, by the runner that runs them, each list in the hub's own order.
typedef ModuleCatalog = Map<RunnerKind, List<String>>;

/// Reads the catalog of the hub whose websocket URL is the argument.
typedef CatalogLoader = Future<ModuleCatalog> Function(String hubUrl);

/// The scope and prefix of the workflow modules a hub serves, as its own page picks them out.
const String _workflowPrefix = '@edge-toolkit/et-ws-';

/// The module a hub's page loads as its own agent rather than offering it as a workflow.
const String _agentModule = '@edge-toolkit/et-ws-wasm-agent';

/// How long a catalog read waits on the hub for each answer.
const Duration _answerWithin = Duration(seconds: 10);

/// Whether the hub's module [name] is a workflow module, as its own page offers them.
///
/// The rest are libraries, models and the page's own agent.
bool offersModule(String name) =>
    name.startsWith(_workflowPrefix) && name != _agentModule;

/// The runners that can run a module whose `main` is [main].
///
/// A Wasm file, a WASI component or a core module, runs on the WASI runner, and a script in a WebView. Any other main,
/// such as a pyo3 module's Python, suits neither.
List<RunnerKind> runnersOf(String main) => main.endsWith('.wasm')
    ? const [RunnerKind.wasi]
    : main.endsWith('.js')
    ? const [RunnerKind.web]
    : const [];

/// The catalog of the modules whose `package.json` [packages] holds, by module name, in the order given.
///
/// A package without a string `main` runs on no runner, and is left out.
ModuleCatalog catalogOf(Map<String, Map<String, Object?>> packages) {
  final catalog = {for (final kind in RunnerKind.values) kind: <String>[]};
  packages.forEach((name, package) {
    final main = package['main'];
    if (main is String) {
      for (final kind in runnersOf(main)) {
        catalog[kind]!.add(name);
      }
    }
  });
  return catalog;
}

/// Reads the catalog of the hub at the websocket URL [hubUrl], over its REST surface.
///
/// Throws when the hub cannot be reached, does not list its modules, or serves a `package.json` that is not JSON;
/// a module the listing names but whose `package.json` the hub does not serve is left out, as its page leaves it.
Future<ModuleCatalog> fetchModuleCatalog(String hubUrl) async {
  final base = httpBase(hubUrl);
  if (base.host.isEmpty) {
    throw FormatException('the hub URL needs a host', hubUrl);
  }
  final http = HttpClient()..connectionTimeout = _answerWithin;
  try {
    final listing = await _getJson(http, base.resolve('modules/'));
    if (listing is! List<Object?>) {
      throw const FormatException('the hub listed its modules as no JSON list');
    }
    final names = listing.whereType<String>().where(offersModule).toList();
    final packages = await Future.wait([
      for (final name in names)
        _getJson(
          http,
          base.resolve('modules/$name/package.json'),
          missingAs: const <String, Object?>{},
        ),
    ]);
    return catalogOf({
      for (final (index, name) in names.indexed)
        if (packages[index] case final Map<String, Object?> package)
          name: package,
    });
  } finally {
    http.close(force: true);
  }
}

/// The JSON at [url], or [missingAs] when the hub answers that it has nothing there.
///
/// Absence is an answer only where the caller gives one: the listing itself must be there.
Future<Object?> _getJson(HttpClient http, Uri url, {Object? missingAs}) async {
  final request = await http.getUrl(url).timeout(_answerWithin);
  final response = await request.close().timeout(_answerWithin);
  final body = await utf8.decodeStream(response).timeout(_answerWithin);
  if (response.statusCode == HttpStatus.notFound && missingAs != null) {
    return missingAs;
  }
  if (response.statusCode != HttpStatus.ok) {
    throw HttpException(
      'the hub answered ${response.statusCode} ${response.reasonPhrase}',
      uri: url,
    );
  }
  return jsonDecode(body);
}

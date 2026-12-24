/// What the app is told to do at launch, read from the arguments its embedder hands `main`.
library;

import 'runner_screen.dart';
import 'runs.dart';

/// One hub module to start at launch.
typedef AutoStart = ({RunnerKind kind, String module});

/// The app's launch arguments, as [parseLaunchArgs] reads them.
typedef LaunchOptions = ({
  String hubUrl,
  List<AutoStart> autoStart,
  List<String> problems,
});

/// How the launch arguments are written, for a message about one that is not understood.
const String launchUsage =
    'usage: [--hub <ws-url>] [--wasi <module>]... [--web <module>]...';

/// Reads the app's launch options from [args].
///
/// `--hub` names the hub, and each `--wasi` or `--web` a hub module to start on that runner at launch, in the order
/// given. Each takes its value as the next argument or after `=`; a next argument that is itself an option is read as
/// that option, so a value starting with `--` is given after `=`.
///
/// What is not understood is set out in the result's problems and otherwise left out, so the app still starts.
LaunchOptions parseLaunchArgs(List<String> args) {
  var hubUrl = defaultHubUrl;
  final autoStart = <AutoStart>[];
  final problems = <String>[];
  const runners = {'--wasi': RunnerKind.wasi, '--web': RunnerKind.web};
  for (var i = 0; i < args.length; i++) {
    final arg = args[i];
    final equals = arg.indexOf('=');
    final name = equals < 0 ? arg : arg.substring(0, equals);
    if (name != '--hub' && !runners.containsKey(name)) {
      problems.add('unknown argument "$arg"; $launchUsage');
      continue;
    }
    final String value;
    if (equals >= 0) {
      value = arg.substring(equals + 1);
    } else if (i + 1 < args.length && !args[i + 1].startsWith('--')) {
      value = args[i += 1];
    } else {
      value = '';
    }
    if (value.isEmpty) {
      problems.add('$name needs a value; $launchUsage');
    } else if (name == '--hub') {
      hubUrl = value;
    } else {
      autoStart.add((kind: runners[name]!, module: value));
    }
  }
  return (hubUrl: hubUrl, autoStart: autoStart, problems: problems);
}

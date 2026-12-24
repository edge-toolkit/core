import 'package:et_app/src/launch_args.dart';
import 'package:et_app/src/runner_screen.dart';
import 'package:et_app/src/runs.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('no arguments start nothing, on the default hub', () {
    final launch = parseLaunchArgs([]);
    expect(launch.hubUrl, defaultHubUrl);
    expect(launch.autoStart, isEmpty);
    expect(launch.problems, isEmpty);
  });

  test('modules to start are kept in order, with the hub, in either form', () {
    final launch = parseLaunchArgs([
      '--web',
      '@edge-toolkit/et-ws-math1',
      '--hub=ws://hub:9/ws',
      '--wasi=@edge-toolkit/et-ws-wasi-math1-sender',
      '--web',
      'm2',
    ]);
    expect(launch.hubUrl, 'ws://hub:9/ws');
    expect(launch.autoStart, [
      (kind: RunnerKind.web, module: '@edge-toolkit/et-ws-math1'),
      (kind: RunnerKind.wasi, module: '@edge-toolkit/et-ws-wasi-math1-sender'),
      (kind: RunnerKind.web, module: 'm2'),
    ]);
    expect(launch.problems, isEmpty);
  });

  test('what is not understood is reported and left out', () {
    final launch = parseLaunchArgs(['--verbose', '--web=', '--wasi']);
    expect(launch.autoStart, isEmpty);
    expect(launch.problems, [
      'unknown argument "--verbose"; $launchUsage',
      '--web needs a value; $launchUsage',
      '--wasi needs a value; $launchUsage',
    ]);
  });

  test('an option with no value leaves the next option to be read as one', () {
    final launch = parseLaunchArgs(['--web', '--wasi=m1', '--hub', '--web']);
    expect(launch.autoStart, [(kind: RunnerKind.wasi, module: 'm1')]);
    expect(launch.problems, [
      '--web needs a value; $launchUsage',
      '--hub needs a value; $launchUsage',
      '--web needs a value; $launchUsage',
    ]);
    expect(launch.hubUrl, defaultHubUrl);
  });
}

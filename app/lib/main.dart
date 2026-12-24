/// The Edge Toolkit app: lends the device's hardware to the app modules compiled into it, and runs a hub's modules.
library;

import 'dart:io';

import 'package:airscope/airscope.dart';
import 'package:material_ui/material_ui.dart';

import 'src/home.dart';
import 'src/launch_args.dart';
import 'src/platform_host.dart';
import 'src/wasi_native.dart';
import 'src/web_runner.dart';

/// Starts the app with the arguments its embedder passes on.
///
/// The desktop runners pass their command line, and `flutter run --dart-entrypoint-args` passes them on every platform.
void main(List<String> args) {
  const appName = 'Edge Toolkit';
  final launch = parseLaunchArgs(args);
  launch.problems.forEach(stderr.writeln);
  runApp(
    MaterialApp(
      title: appName,
      theme: ThemeData(colorSchemeSeed: Colors.teal),
      home: HomeScreen(
        appName: appName,
        modules: const [AirscopeModule()],
        hostFor: PlatformHost.forTabs(),
        runWasi: runWasiModule,
        webRun: (run) => WebRunView(run: run),
        hubUrl: launch.hubUrl,
        autoStart: launch.autoStart,
      ),
    ),
  );
}

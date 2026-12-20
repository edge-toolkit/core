/// The Edge Toolkit app: lends the device's hardware to the app modules compiled into it, and runs a hub's modules.
library;

import 'package:airscope/airscope.dart';
import 'package:material_ui/material_ui.dart';

import 'src/home.dart';
import 'src/platform_host.dart';
import 'src/wasi_native.dart';
import 'src/web_runner.dart';

void main() {
  const appName = 'Edge Toolkit';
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
      ),
    ),
  );
}

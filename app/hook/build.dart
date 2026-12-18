/// Builds `et-int-app-native`, the bridge to the WASI runner, with cargo and bundles it with the app.
///
/// The crate is a member of the repository's Cargo workspace, so this runs cargo from the repository root and leaves
/// the build in its `target/`. A target this does not build for gets no library, and the app says the WASI runner is
/// missing rather than failing to build.
library;

import 'dart:io';

import 'package:code_assets/code_assets.dart';
import 'package:hooks/hooks.dart';

/// The Rust target triple for the platform the app is being built for, or `null` where the bridge is not built yet.
String? rustTarget(CodeConfig code) =>
    switch ((code.targetOS, code.targetArchitecture)) {
      (OS.macOS, Architecture.arm64) => 'aarch64-apple-darwin',
      (OS.macOS, Architecture.x64) => 'x86_64-apple-darwin',
      _ => null,
    };

/// The manifests that decide how the bridge is built, relative to the repository root; cargo's dep-info names every
/// source file, but not these.
const List<String> _manifests = [
  'Cargo.toml',
  'Cargo.lock',
  'app/native/Cargo.toml',
];

/// The cargo profile the bridge is built with, and the directory under `target/<triple>/` cargo puts it in.
///
/// A hook is not told whether Flutter is building for release, so the profile is the user-define `cargo_profile`,
/// `release` unless the app's pubspec says otherwise: a shipped app must never carry an unoptimised runner, while
/// `dev` builds faster for working on the bridge.
({String profile, String directory}) cargoProfile(Object? define) =>
    switch (define) {
      null || 'release' => (profile: 'release', directory: 'release'),
      'dev' => (profile: 'dev', directory: 'debug'),
      _ => throw FormatException(
        'cargo_profile must be release or dev',
        '$define',
      ),
    };

/// Every file a cargo dep-info file, as cargo writes it beside a build, says the build read.
///
/// The file is `<outputs>: <inputs>`, each path separated by a space, with a space inside a path escaped as `\ `.
List<Uri> depInfoInputs(String depInfo) {
  final firstRule = depInfo.split('\n').first;
  final inputs = firstRule.substring(firstRule.indexOf(': ') + 2);
  return inputs
      .split(RegExp(r'(?<!\\) '))
      .where((path) => path.isNotEmpty)
      .map((path) => Uri.file(path.replaceAll(r'\ ', ' ')))
      .toList();
}

/// What the C code some of the bridge's crates compile needs to find the SDK and match the app's deployment target.
///
/// A hook runs with only a few of the environment's variables, which leaves out the SDK the C compiler would otherwise
/// find through them.
Future<Map<String, String>> _appleEnvironment(CodeConfig code) async {
  if (code.targetOS != OS.macOS) {
    return const {};
  }
  final sdk = await Process.run('xcrun', [
    '--sdk',
    'macosx',
    '--show-sdk-path',
  ]);
  final version = code.macOS.deploymentVersion;
  return {
    'SDKROOT': (sdk.stdout as String).trim(),
    'MACOSX_DEPLOYMENT_TARGET': '${version.major}.${version.minor}',
  };
}

void main(List<String> args) async {
  await build(args, (input, output) async {
    if (!input.config.buildCodeAssets) {
      return;
    }
    final target = rustTarget(input.config.code);
    if (target == null) {
      return;
    }
    final root = input.packageRoot.resolve('../');
    final (:profile, :directory) = cargoProfile(
      input.userDefines['cargo_profile'],
    );
    final cargo = await Process.run(
      'cargo',
      [
        'build',
        '--package',
        'et-int-app-native',
        '--target',
        target,
        '--profile',
        profile,
      ],
      workingDirectory: root.toFilePath(),
      environment: await _appleEnvironment(input.config.code),
    );
    if (cargo.exitCode != 0) {
      throw Exception(
        'cargo build of et-int-app-native failed:\n${cargo.stdout}\n${cargo.stderr}',
      );
    }
    final built = root.resolve('target/$target/$directory/');
    final library = built.resolve(
      input.config.code.targetOS.dylibFileName('et_int_app_native'),
    );
    final depInfo = File.fromUri(built.resolve('libet_int_app_native.d'));
    output.assets.code.add(
      CodeAsset(
        package: input.packageName,
        name: 'src/wasi_native.dart',
        linkMode: DynamicLoadingBundled(),
        file: library,
      ),
    );
    output.dependencies.addAll([
      for (final manifest in _manifests) root.resolve(manifest),
      ...depInfoInputs(await depInfo.readAsString()),
    ]);
  });
}

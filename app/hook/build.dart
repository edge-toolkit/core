/// Builds `et-int-app-native`, the bridge to the WASI runner, with cargo and bundles it with the app.
///
/// The crate is a member of the repository's Cargo workspace, so this runs cargo from the repository root and leaves
/// the build in its `target/`. A target this does not build for gets no library, and the app says the WASI runner is
/// missing rather than failing to build.
library;

import 'dart:io';

import 'package:code_assets/code_assets.dart';
import 'package:hooks/hooks.dart';

/// A space between two paths in cargo's dep-info, rather than one escaped as part of a path.
final RegExp _pathSeparator = RegExp(r'(?<!\\) ');

/// The Rust target triple for the platform the app is being built for, or `null` where the bridge is not built yet.
///
/// [iosSdk] is the SDK an iOS build is for, telling a device from the Simulator; other platforms leave it out.
String? rustTarget(OS os, Architecture architecture, {IOSSdk? iosSdk}) =>
    switch ((os, architecture)) {
      (OS.macOS, Architecture.arm64) => 'aarch64-apple-darwin',
      (OS.macOS, Architecture.x64) => 'x86_64-apple-darwin',
      (OS.iOS, Architecture.arm64) when iosSdk == IOSSdk.iPhoneSimulator =>
        'aarch64-apple-ios-sim',
      (OS.iOS, Architecture.arm64) => 'aarch64-apple-ios',
      (OS.iOS, Architecture.x64) => 'x86_64-apple-ios',
      (OS.android, Architecture.arm64) => 'aarch64-linux-android',
      (OS.android, Architecture.arm) => 'armv7-linux-androideabi',
      (OS.android, Architecture.x64) => 'x86_64-linux-android',
      (OS.windows, Architecture.x64) => 'x86_64-pc-windows-gnullvm',
      (OS.linux, Architecture.x64) => 'x86_64-unknown-linux-gnu',
      (OS.linux, Architecture.arm64) => 'aarch64-unknown-linux-gnu',
      _ => null,
    };

/// What cargo needs to link [target] for Android at [api], with the NDK whose `clang` is [compiler].
///
/// The NDK names a clang for each target and API level beside its plain one, which passes clang the target it builds
/// for; both the linker and the C code some crates compile use it. Its 32-bit ARM clang says `armv7a` where Rust says
/// `armv7`. On a Windows host, where [compiler] is `clang.exe`, that per-target clang is a `.cmd` script.
Map<String, String> androidEnvironment(Uri compiler, String target, int api) {
  final clangTarget = target.replaceFirst('armv7-', 'armv7a-');
  final bin = compiler.resolve('.');
  final windows = compiler.path.toLowerCase().endsWith('.exe');
  final script = windows ? '.cmd' : '';
  final executable = windows ? '.exe' : '';
  final clang = bin.resolve('$clangTarget$api-clang$script').toFilePath();
  final archiver = bin.resolve('llvm-ar$executable').toFilePath();
  final variable = target.replaceAll('-', '_');
  return {
    'CARGO_TARGET_${variable.toUpperCase()}_LINKER': clang,
    'CC_$variable': clang,
    'AR_$variable': archiver,
  };
}

/// The manifests that decide how the bridge is built, relative to the repository root.
///
/// Cargo's dep-info names every source file, but not these.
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

/// The name of the dep-info file cargo writes beside [library]: the library's own name with a `.d` extension.
///
/// Only the name differs between platforms, as `libet_int_app_native.d` beside a `.dylib` or `.so` and
/// `et_int_app_native.d` beside a `.dll`, which Windows names without the `lib` prefix.
String depInfoFileName(Uri library) {
  final name = library.pathSegments.last;
  return '${name.substring(0, name.lastIndexOf('.'))}.d';
}

/// Every file a cargo dep-info file, as cargo writes it beside a build, says the build read.
///
/// The file is `<outputs>: <inputs>`, each path separated by a space, with a space inside a path escaped as `\ `.
List<Uri> depInfoInputs(String depInfo) {
  final firstRule = depInfo.split('\n').first;
  final inputs = firstRule.substring(firstRule.indexOf(': ') + 2);
  return inputs
      .split(_pathSeparator)
      .where((path) => path.isNotEmpty)
      .map((path) => Uri.file(path.replaceAll(r'\ ', ' ')))
      .toList();
}

/// What the C code some of the bridge's crates compile needs to find the SDK and match the app's deployment target.
///
/// A hook runs with only a few of the environment's variables, which leaves out the SDK the C compiler would otherwise
/// find through them.
Future<Map<String, String>> _appleEnvironment(
  String sdk,
  String deploymentVariable,
  AppleVersion version,
) async {
  final arguments = ['--sdk', sdk, '--show-sdk-path'];
  final path = await Process.run('xcrun', arguments);
  if (path.exitCode != 0) {
    throw ProcessException(
      'xcrun',
      arguments,
      'finding the $sdk SDK failed:\n${path.stderr}',
      path.exitCode,
    );
  }
  return {
    'SDKROOT': (path.stdout as String).trim(),
    deploymentVariable: '${version.major}.${version.minor}',
  };
}

/// The environment cargo builds [target] with, for the platform [code] describes.
Future<Map<String, String>> _cargoEnvironment(
  CodeConfig code,
  String target,
) async => switch (code.targetOS) {
  OS.macOS => await _appleEnvironment(
    'macosx',
    'MACOSX_DEPLOYMENT_TARGET',
    code.macOS.deploymentVersion,
  ),
  OS.iOS => await _appleEnvironment(
    code.iOS.targetSdk.type,
    'IPHONEOS_DEPLOYMENT_TARGET',
    code.iOS.deploymentVersion,
  ),
  OS.android => androidEnvironment(
    code.cCompiler!.compiler,
    target,
    code.android.targetNdkApi,
  ),
  _ => const {},
};

void main(List<String> args) async {
  await build(args, (input, output) async {
    if (!input.config.buildCodeAssets) {
      return;
    }
    final code = input.config.code;
    final target = rustTarget(
      code.targetOS,
      code.targetArchitecture,
      iosSdk: code.targetOS == OS.iOS ? code.iOS.targetSdk : null,
    );
    if (target == null) {
      return;
    }
    final root = input.packageRoot.resolve('../');
    final (:profile, :directory) = cargoProfile(
      input.userDefines['cargo_profile'],
    );
    final arguments = [
      'build',
      '--package',
      'et-int-app-native',
      '--target',
      target,
      '--profile',
      profile,
    ];
    final cargo = await Process.run(
      'cargo',
      arguments,
      workingDirectory: root.toFilePath(),
      environment: await _cargoEnvironment(code, target),
    );
    if (cargo.exitCode != 0) {
      throw ProcessException(
        'cargo',
        arguments,
        'cargo build of et-int-app-native failed:\n${cargo.stdout}\n${cargo.stderr}',
        cargo.exitCode,
      );
    }
    final built = root.resolve('target/$target/$directory/');
    final library = built.resolve(
      input.config.code.targetOS.dylibFileName('et_int_app_native'),
    );
    final depInfo = File.fromUri(built.resolve(depInfoFileName(library)));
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

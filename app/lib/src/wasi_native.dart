/// The WASI runner, bridged from Rust: `et-int-app-native`, which the build hook compiles and bundles.
library;

import 'dart:async';
import 'dart:ffi';

import 'package:ffi/ffi.dart';

import 'runs.dart';

typedef _LineNative = Void Function(Uint8 stream, Pointer<Utf8> line);
typedef _DoneNative = Void Function(Pointer<Utf8> error);

@Native<
  Pointer<Void> Function(
    Pointer<Utf8>,
    Pointer<Utf8>,
    Pointer<Utf8>,
    Pointer<NativeFunction<_LineNative>>,
    Pointer<NativeFunction<_DoneNative>>,
  )
>(symbol: 'et_app_wasi_run')
external Pointer<Void> _run(
  Pointer<Utf8> serverUrl,
  Pointer<Utf8> module,
  Pointer<Utf8> agentId,
  Pointer<NativeFunction<_LineNative>> onLine,
  Pointer<NativeFunction<_DoneNative>> onDone,
);

@Native<Void Function(Pointer<Utf8>)>(symbol: 'et_app_string_free')
external void _free(Pointer<Utf8> text);

@Native<Void Function(Pointer<Void>)>(symbol: 'et_app_wasi_stop')
external void _stop(Pointer<Void> handle);

@Native<Void Function(Pointer<Void>)>(symbol: 'et_app_wasi_free')
external void _freeRun(Pointer<Void> handle);

/// Takes a string the bridge handed over, freeing its copy.
String _take(Pointer<Utf8> text) {
  final owned = text.toDartString();
  _free(text);
  return owned;
}

/// Runs [module] from the hub at [hubUrl] on the WASI runner as the agent [agentId].
///
/// It reports each line to [onLine], until the module is over or [stop] completes.
///
/// Completes when the module is over, with an error saying why if it did not finish. Throws [UnsupportedError] at
/// once where the bridge is not built for this platform.
Future<void> runWasiModule(
  String hubUrl,
  String module,
  String agentId,
  void Function(RunStream stream, String line) onLine,
  Future<void> stop,
) {
  final done = Completer<void>();
  late final NativeCallable<_LineNative> lines;
  late final NativeCallable<_DoneNative> outcome;
  // The handle stays the run's until its outcome arrives, which frees it; Dart's one thread orders the two.
  var handle = nullptr.cast<Void>();
  lines = NativeCallable<_LineNative>.listener((
    int stream,
    Pointer<Utf8> line,
  ) {
    onLine(RunStream.values[stream], _take(line));
  });
  outcome = NativeCallable<_DoneNative>.listener((Pointer<Utf8> error) {
    lines.close();
    outcome.close();
    _freeRun(handle);
    handle = nullptr.cast<Void>();
    if (error == nullptr) {
      done.complete();
    } else {
      done.completeError(Exception(_take(error)));
    }
  });
  final url = hubUrl.toNativeUtf8();
  final name = module.toNativeUtf8();
  final agent = agentId.toNativeUtf8();
  try {
    handle = _run(
      url,
      name,
      agent,
      lines.nativeFunction,
      outcome.nativeFunction,
    );
    unawaited(
      stop.then((_) {
        if (handle != nullptr) {
          _stop(handle);
        }
      }),
    );
    // Dart reports a native library it cannot find only as this error.
    // ignore: avoid_catching_errors
  } on ArgumentError {
    lines.close();
    outcome.close();
    throw UnsupportedError('The WASI runner is not built for this platform.');
  } finally {
    malloc
      ..free(url)
      ..free(name)
      ..free(agent);
  }
  return done.future;
}

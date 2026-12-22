// How the web runner loads its page into the platform's WebView, through a WebView that only records what it is asked.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:et_app/src/runs.dart';
import 'package:et_app/src/web_runner.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:webview_flutter/webview_flutter.dart' show WebViewWidget;
import 'package:webview_flutter_platform_interface/webview_flutter_platform_interface.dart';
import 'package:webview_win_floating/webview_win_floating.dart'
    show WindowsWebViewControllerCreationParams;

/// A controller that keeps what it is asked to do.
final class _Controller extends PlatformWebViewController {
  _Controller(super.params) : super.implementation();

  /// Each load, as `html <base URL>` or `request <URL>`.
  final loads = <String>[];

  /// The HTML of each `loadHtmlString`.
  final pages = <String>[];

  /// Each script run in the page.
  final scripts = <String>[];

  /// What the page's reporting channel delivers to.
  void Function(JavaScriptMessage)? channel;

  /// The navigation delegate last set.
  _Delegate? delegate;

  /// What setting the navigation delegate waits on, when anything.
  Future<void>? delegateGate;

  @override
  Future<void> setJavaScriptMode(JavaScriptMode javaScriptMode) async {}

  @override
  Future<void> addJavaScriptChannel(
    JavaScriptChannelParams javaScriptChannelParams,
  ) async {
    channel = javaScriptChannelParams.onMessageReceived;
  }

  @override
  Future<void> loadHtmlString(String html, {String? baseUrl}) async {
    loads.add('html $baseUrl');
    pages.add(html);
  }

  @override
  Future<void> loadRequest(LoadRequestParams params) async {
    loads.add('request ${params.uri}');
  }

  @override
  Future<void> setPlatformNavigationDelegate(
    PlatformNavigationDelegate handler,
  ) async {
    delegate = handler as _Delegate;
    await delegateGate;
  }

  /// How many documents open before the page's channel is in one.
  int withoutChannel = 0;

  @override
  Future<Object> runJavaScriptReturningResult(String javaScript) async {
    expect(javaScript, 'typeof EtRun !== "undefined"');
    return withoutChannel-- <= 0;
  }

  @override
  Future<void> runJavaScript(String javaScript) async {
    scripts.add(javaScript);
  }
}

/// A navigation delegate that keeps its callbacks, for the test to call as a load ends or fails.
final class _Delegate extends PlatformNavigationDelegate {
  _Delegate(super.params) : super.implementation();

  /// The callback for a finished page.
  PageEventCallback? onPageFinished;

  /// The callback for an HTTP error status.
  HttpResponseErrorCallback? onHttpError;

  /// The callback for a load that failed.
  WebResourceErrorCallback? onWebResourceError;

  /// The callback for a certificate the WebView rejected.
  SslAuthErrorCallback? onSslAuthError;

  @override
  Future<void> setOnSSlAuthError(SslAuthErrorCallback onSslAuthError) async {
    this.onSslAuthError = onSslAuthError;
  }

  @override
  Future<void> setOnPageFinished(PageEventCallback onPageFinished) async {
    this.onPageFinished = onPageFinished;
  }

  @override
  Future<void> setOnHttpError(HttpResponseErrorCallback onHttpError) async {
    this.onHttpError = onHttpError;
  }

  @override
  Future<void> setOnWebResourceError(
    WebResourceErrorCallback onWebResourceError,
  ) async {
    this.onWebResourceError = onWebResourceError;
  }
}

/// A rejected certificate, recording whether the page cancelled the load.
final class _SslError extends PlatformSslAuthError {
  _SslError() : super(certificate: null, description: 'expired');

  /// Whether the load was cancelled.
  bool cancelled = false;

  @override
  Future<void> cancel() async => cancelled = true;

  @override
  Future<void> proceed() async {}
}

/// A WebView that draws nothing, filling its space as a real one does.
final class _Widget extends PlatformWebViewWidget {
  _Widget(super.params) : super.implementation();

  @override
  Widget build(BuildContext context) => const SizedBox.expand();
}

/// The platform, keeping every controller it makes.
final class _Platform extends WebViewPlatform {
  _Platform({this.delegateGate});

  final controllers = <_Controller>[];

  /// What each controller's setting of its navigation delegate waits on, when anything.
  final Future<void>? delegateGate;

  @override
  PlatformWebViewController createPlatformWebViewController(
    PlatformWebViewControllerCreationParams params,
  ) {
    final controller = _Controller(params)..delegateGate = delegateGate;
    controllers.add(controller);
    return controller;
  }

  @override
  PlatformNavigationDelegate createPlatformNavigationDelegate(
    PlatformNavigationDelegateCreationParams params,
  ) => _Delegate(params);

  @override
  PlatformWebViewWidget createPlatformWebViewWidget(
    PlatformWebViewWidgetCreationParams params,
  ) => _Widget(params);
}

/// Shows a view running [module] against the hub at [hubUrl], returning the run and the controller it loads.
Future<(ModuleRun, _Controller)> _show(
  WidgetTester tester, {
  String hubUrl = 'ws://hub:8080/ws',
  String module = 'my-module',
  Future<void>? delegateGate,
}) async {
  final platform = _Platform(delegateGate: delegateGate);
  WebViewPlatform.instance = platform;
  final run = ModuleRun(kind: RunnerKind.web, module: module, hubUrl: hubUrl);
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(body: WebRunView(run: run)),
    ),
  );
  await tester.pumpAndSettle();
  return (run, platform.controllers.single);
}

/// Shows a view on Windows and checks that [failing] ends its run before the runner page is written.
Future<void> _failsOnWindows(
  WidgetTester tester,
  void Function(_Delegate delegate, ModuleRun run) failing,
) async {
  debugDefaultTargetPlatformOverride = TargetPlatform.windows;
  final (run, controller) = await _show(tester);
  failing(controller.delegate!, run);
  await tester.pumpAndSettle();
  expect(run.state, RunState.failed);
  controller.delegate!.onPageFinished!('http://hub:8080/health');
  expect(controller.scripts, isEmpty);
  debugDefaultTargetPlatformOverride = null;
}

void main() {
  test('only Windows loads the page over one the hub serves', () {
    expect(honoursBaseUrl, isTrue);
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    expect(honoursBaseUrl, isFalse);
    debugDefaultTargetPlatformOverride = null;
  });

  test('the page is written over the document it was meant for, quoted as a string', () {
    final script = writeDocumentScript(
      '<p>"it\'s"</p>\n</script>',
      Uri.parse('http://hub:8080/health'),
    );
    const guard = 'if(location.href==="http://hub:8080/health"){';
    const write = 'document.open();document.write(';
    expect(script, startsWith('$guard$write'));
    expect(script, endsWith(');document.close();}'));
    final quoted = script.substring(
      '$guard$write'.length,
      script.length - ');document.close();}'.length,
    );
    expect(jsonDecode(quoted), '<p>"it\'s"</p>\n</script>');
  });

  test("only Windows is told where to keep the WebView's data", () {
    expect(
      webViewParams({}),
      isNot(isA<WindowsWebViewControllerCreationParams>()),
    );
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    String? folder(Map<String, String> environment) => (webViewParams(
      environment,
    ) as WindowsWebViewControllerCreationParams).userDataFolder;
    expect(
      folder({'LOCALAPPDATA': r'C:\Users\me\AppData\Local'}),
      r'C:\Users\me\AppData\Local\Edge Toolkit\WebView2',
    );
    expect(folder({}), startsWith(Directory.systemTemp.path));
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('a hidden tab moves its WebView away on Windows alone', (
    tester,
  ) async {
    // Where the WebView is laid out while its tab is shown, hidden and shown again.
    Future<List<Rect>> places() async {
      final platform = _Platform();
      WebViewPlatform.instance = platform;
      final run = ModuleRun(
        kind: RunnerKind.web,
        module: 'my-module',
        hubUrl: 'ws://hub:8080/ws',
      );
      final laidOut = <Rect>[];
      for (final shown in [0, 1, 0]) {
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: IndexedStack(
                index: shown,
                children: [
                  WebRunView(key: ValueKey(run), run: run),
                  const Text('another tab'),
                ],
              ),
            ),
          ),
        );
        final view = find.byType(WebViewWidget, skipOffstage: false);
        laidOut.add(tester.getRect(view));
      }
      // One controller throughout, so the page was never dropped.
      expect(platform.controllers, hasLength(1));
      return laidOut;
    }

    const full = Rect.fromLTWH(0, 0, 800, 120);
    expect(await places(), [full, full, full]);
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    final [shown, hidden, shownAgain] = await places();
    expect([shown, shownAgain], [full, full]);
    expect(hidden.right, lessThan(0));
    // The plugin moves the WebView only when its size changes.
    expect(hidden.size, isNot(full.size));
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('the page is loaded at the hub, and its reports reach the run', (
    tester,
  ) async {
    final (run, controller) = await _show(tester);
    expect(controller.loads, ['html http://hub:8080/']);
    expect(controller.pages.single, contains('my-module'));

    controller.channel!(const JavaScriptMessage(message: 'log\n\nhello'));
    expect(run.lines.map((line) => line.text), contains('hello'));

    run.stop();
    await tester.pumpAndSettle();
    expect(controller.loads.last, 'html null');
    expect(controller.pages.last, '<!DOCTYPE html>');
  });

  testWidgets('on Windows the page is written over the hub health page once', (
    tester,
  ) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    final (run, controller) = await _show(tester);
    expect(controller.loads, ['request http://hub:8080/health']);
    expect(controller.scripts, isEmpty);

    controller.delegate!.onPageFinished!('http://hub:8080/health');
    await tester.pumpAndSettle();
    expect(controller.scripts.single, contains('my-module'));

    controller.delegate!.onPageFinished!('http://hub:8080/health');
    run.stop();
    await tester.pumpAndSettle();
    controller.delegate!.onPageFinished!('about:blank');
    expect(controller.scripts, hasLength(1));
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('on Windows a health page without the channel is loaded again', (
    tester,
  ) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    final (run, controller) = await _show(tester);
    controller.withoutChannel = 1;
    controller.delegate!.onPageFinished!('http://hub:8080/health');
    await tester.pumpAndSettle();
    expect(controller.scripts, isEmpty);
    expect(controller.loads, hasLength(2));
    expect(controller.loads.last, 'request http://hub:8080/health');

    controller.delegate!.onPageFinished!('http://hub:8080/health');
    await tester.pumpAndSettle();
    expect(controller.scripts.single, contains('my-module'));
    expect(run.state, RunState.running);
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets('on Windows a channel that never comes ends the run', (
    tester,
  ) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    final (run, controller) = await _show(tester);
    controller.withoutChannel = 1000;
    for (var load = 0; load < 10; load++) {
      expect(run.state, RunState.running);
      controller.delegate!.onPageFinished!('http://hub:8080/health');
      await tester.pumpAndSettle();
    }
    expect(run.state, RunState.failed);
    expect(run.error, contains('no channel'));
    expect(controller.loads, hasLength(10));
    expect(controller.scripts, isEmpty);
    debugDefaultTargetPlatformOverride = null;
  });

  testWidgets(
    'on Windows a run stopped while its channel is looked for writes no page',
    (tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.windows;
      final (run, controller) = await _show(tester);
      run.stop();
      controller.delegate!.onPageFinished!('http://hub:8080/health');
      await tester.pumpAndSettle();
      expect(controller.scripts, isEmpty);
      debugDefaultTargetPlatformOverride = null;
    },
  );

  testWidgets(
    'on Windows a health page finished away from the hub ends the run',
    (tester) async {
      await _failsOnWindows(
        tester,
        (delegate, _) => delegate.onPageFinished!('http://elsewhere/health'),
      );
    },
  );

  testWidgets(
    'on Windows a health page redirected within the hub ends the run',
    (tester) async {
      await _failsOnWindows(
        tester,
        (delegate, _) => delegate.onPageFinished!('http://hub:8080/status'),
      );
    },
  );

  testWidgets('on Windows an HTTP error from the health page ends the run', (
    tester,
  ) async {
    await _failsOnWindows(tester, (delegate, run) {
      // An error from anything but the health page leaves the run going.
      final other = Uri.parse('http://hub:8080/favicon.ico');
      delegate.onHttpError!(
        HttpResponseError(
          request: WebResourceRequest(uri: other),
          response: WebResourceResponse(uri: other, statusCode: 404),
        ),
      );
      expect(run.state, RunState.running);
      final health = Uri.parse('http://hub:8080/health');
      delegate.onHttpError!(
        HttpResponseError(
          request: WebResourceRequest(uri: health),
          response: WebResourceResponse(uri: health, statusCode: 503),
        ),
      );
    });
  });

  testWidgets('on Windows a health page that does not load ends the run', (
    tester,
  ) async {
    await _failsOnWindows(tester, (delegate, run) {
      delegate.onWebResourceError!(
        const WebResourceError(
          errorCode: 1,
          description: 'other',
          url: 'http://hub:8080/favicon.ico',
        ),
      );
      expect(run.state, RunState.running);
      delegate.onWebResourceError!(
        const WebResourceError(
          errorCode: 2,
          description: 'hostLookup',
          url: 'http://hub:8080/health',
        ),
      );
    });
  });

  testWidgets(
    'on Windows a health page with an untrusted certificate ends the run',
    (tester) async {
      final error = _SslError();
      // Windows then finishes at the health page it refused, which the helper checks writes nothing.
      await _failsOnWindows(
        tester,
        (delegate, _) => delegate.onSslAuthError!(error),
      );
      expect(error.cancelled, isTrue);
    },
  );

  testWidgets(
    'on Windows a run stopped while the page is set up loads no health page',
    (tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.windows;
      final gate = Completer<void>();
      final (run, controller) = await _show(tester, delegateGate: gate.future);
      run.stop();
      await tester.pumpAndSettle();
      gate.complete();
      await tester.pumpAndSettle();
      expect(controller.loads, ['html null']);
      debugDefaultTargetPlatformOverride = null;
    },
  );

  testWidgets('a hub URL that is not a websocket one ends the run', (
    tester,
  ) async {
    final (run, controller) = await _show(tester, hubUrl: 'http://hub/ws');
    expect(run.state, RunState.failed);
    expect(controller.loads, isEmpty);
  });
}

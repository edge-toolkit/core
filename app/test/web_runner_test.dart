// How the web runner loads its page into the platform's WebView, through a WebView that only records what it is asked.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:et_app/src/runs.dart';
import 'package:et_app/src/web_runner.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:webview_flutter/webview_flutter.dart' show WebViewWidget;
import 'package:webview_flutter_platform_interface/webview_flutter_platform_interface.dart';
import 'package:webview_plus/webview_plus.dart'
    show WebviewBaseController, WebviewWidget;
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
    addTearDown(() => debugDefaultTargetPlatformOverride = null);
    expect(honoursBaseUrl, isTrue);
    debugDefaultTargetPlatformOverride = TargetPlatform.linux;
    expect(honoursBaseUrl, isTrue);
    debugDefaultTargetPlatformOverride = TargetPlatform.windows;
    expect(honoursBaseUrl, isFalse);
  });

  test('only Windows lays the WebView over the window, and only Linux runs on webview_plus', () {
    addTearDown(() => debugDefaultTargetPlatformOverride = null);
    final over = <TargetPlatform>[];
    final plus = <TargetPlatform>[];
    for (final platform in TargetPlatform.values) {
      debugDefaultTargetPlatformOverride = platform;
      if (drawsOverWindow) {
        over.add(platform);
      }
      if (usesWebviewPlus) {
        plus.add(platform);
      }
    }
    expect(over, [TargetPlatform.windows]);
    expect(plus, [TargetPlatform.linux]);
  });

  test('the page reports through the channel it is given', () {
    expect(
      webRunnerPage('ws://hub/ws', 'm', 't'),
      contains('const post = EtRun.postMessage.bind(EtRun);'),
    );
    expect(
      webRunnerPage('ws://hub/ws', 'm', 't', channel: plusChannel),
      contains(
        'const post = WebviewPlusChannel.postMessage.bind(WebviewPlusChannel);',
      ),
    );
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

  testWidgets(
    'on Linux the page is loaded at the hub through webview_plus, and hidden with its tab',
    (tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.linux;
      final calls = _plusLinux(tester);
      final run = _webRun();
      await _showPlus(tester, run, 0);

      final created = calls.firstWhere((call) => call.method == 'create');
      expect((created.arguments as Map)['initialData'], isNull);
      final page = _pages(calls).single.arguments as Map;
      expect(page['baseUrl'], 'http://hub:8080/');
      expect(page['html'], contains('my-module'));
      expect(page['html'], contains('WebviewPlusChannel.postMessage'));
      expect(_tickerOn(tester), isTrue);
      await _showPlus(tester, run, 1);
      expect(_tickerOn(tester), isFalse);
      await _showPlus(tester, run, 0);
      expect(_tickerOn(tester), isTrue);

      final view = _plusView(tester);
      final controller = WebviewBaseController.init(0);
      view.onMessageReceived!(controller, 'log\n\nhello');
      expect(run.lines.map((line) => line.text), contains('hello'));

      run.stop();
      await tester.pump();
      final last = calls.last;
      expect(last.method, 'loadHtmlString');
      expect((last.arguments as Map)['html'], '<!DOCTYPE html>');
      // The empty page's own load failing is no failure of the run.
      view.onLoadError!(controller, Uri.parse('about:blank'), 1, 'gone');
      expect(run.state, RunState.running);
      debugDefaultTargetPlatformOverride = null;
    },
  );

  testWidgets(
    'on Linux a page that does not load, or a WebView not made, ends the run',
    (tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.linux;
      final calls = _plusLinux(tester);
      final controller = WebviewBaseController.init(0);

      final unloaded = _webRun();
      await _showPlus(tester, unloaded, 0);
      expect(_emptyings(calls), isEmpty);
      _plusView(tester).onLoadError!(
        controller,
        Uri.parse('http://hub:8080/'),
        7,
        'refused',
      );
      await tester.pump();
      expect(unloaded.state, RunState.failed);
      expect(unloaded.error, contains('did not load from http://hub:8080/'));
      // The WebView it was loaded in is emptied, as ending the run does not stop it.
      expect(_emptyings(calls), hasLength(1));

      final unmade = _webRun();
      await _showPlus(tester, unmade, 0);
      _plusView(tester).onCreationError!(StateError('no WebKitGTK'));
      expect(unmade.error, contains('no WebKitGTK'));

      final stopped = _webRun()..stop();
      await _showPlus(tester, stopped, 0);
      _plusView(tester).onCreationError!(StateError('too late'));
      expect(stopped.error, isNot(contains('too late')));

      final unreachable = _webRun(hubUrl: 'http://hub/ws');
      await _showPlus(tester, unreachable, 0);
      expect(unreachable.state, RunState.failed);
      expect(find.byType(WebviewWidget), findsNothing);
      debugDefaultTargetPlatformOverride = null;
    },
  );

  testWidgets(
    'on Linux a run stopped before its WebView is made never loads its page',
    (tester) => _endedBeforeMade(tester, (run) async {
      run.stop();
      await tester.pump();
    }),
  );

  testWidgets(
    'on Linux a WebView the plugin fails to make ends the run in time',
    (tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.linux;
      addTearDown(() => debugDefaultTargetPlatformOverride = null);
      _plusLinux(tester, failCreate: true);
      final run = _webRun();
      await _showPlus(tester, run, 0);
      await tester.pump(webViewMadeWithin - const Duration(seconds: 1));
      expect(run.state, RunState.running);
      await tester.pump(const Duration(seconds: 1));
      expect(run.state, RunState.failed);
      expect(run.error, 'the WebView was not made within 30s');
    },
  );

  testWidgets(
    'on Linux a WebView made only after its run timed out never loads its page',
    (tester) => _endedBeforeMade(tester, (run) async {
      await tester.pump(webViewMadeWithin);
      expect(run.state, RunState.failed);
    }),
  );

  testWidgets(
    'on Linux a run stopped after its WebView is gone stops quietly',
    (tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.linux;
      addTearDown(() => debugDefaultTargetPlatformOverride = null);
      var gone = false;
      final calls = _plusLinux(tester, disposed: () => gone);
      final run = _webRun();
      await _showPlus(tester, run, 0);
      gone = true;
      run.stop();
      await tester.pump();
      expect(_emptyings(calls), hasLength(1));
      expect(tester.takeException(), isNull);
      expect(run.state, RunState.running);
    },
  );

  testWidgets('on Linux a page the WebView refuses to load ends the run', (
    tester,
  ) async {
    debugDefaultTargetPlatformOverride = TargetPlatform.linux;
    addTearDown(() => debugDefaultTargetPlatformOverride = null);
    _plusLinux(tester, disposed: () => true);
    final run = _webRun();
    await _showPlus(tester, run, 0);
    await tester.pump();
    expect(run.state, RunState.failed);
    expect(run.error, contains('the runner page was not loaded'));
  });
}

/// Shows a Linux run, has [end] end it before its WebView is made, then makes it, which must load no page into it.
Future<void> _endedBeforeMade(
  WidgetTester tester,
  Future<void> Function(ModuleRun run) end,
) async {
  debugDefaultTargetPlatformOverride = TargetPlatform.linux;
  addTearDown(() => debugDefaultTargetPlatformOverride = null);
  final created = Completer<void>();
  final calls = _plusLinux(tester, create: created);
  final run = _webRun();
  await _showPlus(tester, run, 0);
  await end(run);
  created.complete();
  await tester.pump();
  await tester.pump();
  expect(calls.where((call) => call.method == 'create'), hasLength(1));
  expect(_pages(calls), isEmpty);
}

/// The page loads among [calls] that empty a WebView.
Iterable<MethodCall> _emptyings(List<MethodCall> calls) =>
    _loads(calls)
        .where((call) => (call.arguments as Map)['html'] == '<!DOCTYPE html>');

/// The page loads among [calls] that load the runner page.
Iterable<MethodCall> _pages(List<MethodCall> calls) =>
    _loads(calls)
        .where((call) => (call.arguments as Map)['html'] != '<!DOCTYPE html>');

Iterable<MethodCall> _loads(List<MethodCall> calls) =>
    calls.where((call) => call.method == 'loadHtmlString');

/// Answers webview_plus's Linux channels as an embedded WebView would, and gives every call made on them.
///
/// A WebView is made once [create] completes, when given, and never when [failCreate]; it refuses every call while
/// [disposed] says so, as a WebView whose tab was closed does.
List<MethodCall> _plusLinux(
  WidgetTester tester, {
  Completer<void>? create,
  bool failCreate = false,
  bool Function()? disposed,
}) {
  final calls = <MethodCall>[];
  final messenger = tester.binding.defaultBinaryMessenger;
  const global = MethodChannel('plugins.noam.me/webview_plus_linux');
  final views = <MethodChannel>[];
  messenger.setMockMethodCallHandler(global, (call) async {
    calls.add(call);
    if (call.method != 'create') {
      return null;
    }
    if (failCreate) {
      throw PlatformException(code: 'unavailable', message: 'no WebKitGTK');
    }
    await create?.future;
    final view = MethodChannel(
      'webview_plus_${(call.arguments as Map)['viewId']}',
    );
    views.add(view);
    messenger.setMockMethodCallHandler(view, (call) async {
      calls.add(call);
      if (disposed?.call() ?? false) {
        throw PlatformException(code: 'disposed', message: 'gone');
      }
      return null;
    });
    return {'embedded': true};
  });
  addTearDown(() {
    messenger.setMockMethodCallHandler(global, null);
    for (final view in views) {
      messenger.setMockMethodCallHandler(view, null);
    }
  });
  return calls;
}

ModuleRun _webRun({String hubUrl = 'ws://hub:8080/ws'}) =>
    ModuleRun(kind: RunnerKind.web, module: 'my-module', hubUrl: hubUrl);

/// Shows [run] in the first of two tabs, with the tab at [index] shown.
Future<void> _showPlus(WidgetTester tester, ModuleRun run, int index) async {
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: IndexedStack(
          index: index,
          children: [
            WebRunView(key: ValueKey(run), run: run),
            const Text('another tab'),
          ],
        ),
      ),
    ),
  );
  await tester.pump();
}

WebviewWidget _plusView(WidgetTester tester) =>
    tester.widget(find.byType(WebviewWidget, skipOffstage: false));

/// Whether the Linux WebView's ticker mode, which webview_plus shows it by, is on.
bool _tickerOn(WidgetTester tester) => tester
    .widget<TickerMode>(
      find
          .ancestor(
            of: find.byType(WebviewWidget, skipOffstage: false),
            matching: find.byType(TickerMode, skipOffstage: false),
          )
          .first,
    )
    .enabled;

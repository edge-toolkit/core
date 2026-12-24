import 'dart:convert';
import 'dart:io';

import 'package:et_app/src/hub_catalog.dart';
import 'package:et_app/src/runs.dart';
import 'package:flutter_test/flutter_test.dart';

/// A hub on the loopback serving [files] by path, answering 404 for any other.
Future<HttpServer> _serve(Map<String, Object> files) async {
  final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
  server.listen((request) async {
    final response = request.response;
    final body = files[request.uri.path];
    if (body == null) {
      response.statusCode = HttpStatus.notFound;
    } else if (body is int) {
      response.statusCode = body;
    } else {
      response.write(body is String ? body : jsonEncode(body));
    }
    await response.close();
  });
  return server;
}

String _hub(HttpServer server) => 'ws://127.0.0.1:${server.port}/ws';

void main() {
  test("a module's main says which runners can run it", () {
    expect(runnersOf('m.wasm'), [RunnerKind.wasi]);
    expect(runnersOf('m.js'), [RunnerKind.web]);
    expect(runnersOf('m.py'), isEmpty);
    expect(runnersOf(''), isEmpty);
  });

  test("only workflow modules are offered, not the page's agent", () {
    expect(offersModule('@edge-toolkit/et-ws-math1'), isTrue);
    expect(offersModule('@edge-toolkit/et-ws-wasi-math1'), isTrue);
    expect(offersModule('@edge-toolkit/et-ws-wasm-agent'), isFalse);
    expect(offersModule('@edge-toolkit/et-model-llm1'), isFalse);
    expect(offersModule('pyodide'), isFalse);
  });

  test(
    'a catalog sorts packages by runner, leaving out those with no main',
    () {
      expect(
        catalogOf({
          'a': {'main': 'a.wasm'},
          'b': {'main': 'b.js'},
          'c': {'main': 'c.py'},
          'd': {},
          'e': {'main': 3},
          'f': {'main': 'f.wasm'},
        }),
        {
          RunnerKind.wasi: ['a', 'f'],
          RunnerKind.web: ['b'],
        },
      );
    },
  );

  test("a hub's catalog is read from its listing and packages", () async {
    final server = await _serve({
      '/modules/': [
        '@edge-toolkit/et-ws-wasi-math1',
        '@edge-toolkit/et-ws-math1',
        '@edge-toolkit/et-ws-pyo3-math1',
        '@edge-toolkit/et-ws-wasm-agent',
        '@edge-toolkit/et-ws-gone',
        'pyodide',
        7,
      ],
      '/modules/@edge-toolkit/et-ws-wasi-math1/package.json': {
        'main': 'et_ws_wasi_math1.wasm',
      },
      '/modules/@edge-toolkit/et-ws-math1/package.json': {
        'main': 'et_ws_math1.js',
      },
      '/modules/@edge-toolkit/et-ws-pyo3-math1/package.json': {
        'main': 'et_ws_pyo3_math1.py',
      },
    });
    addTearDown(server.close);

    expect(await fetchModuleCatalog(_hub(server)), {
      RunnerKind.wasi: ['@edge-toolkit/et-ws-wasi-math1'],
      RunnerKind.web: ['@edge-toolkit/et-ws-math1'],
    });
  });

  test(
    'a hub that does not list its modules as a list cannot be read',
    () async {
      final server = await _serve({
        '/modules/': {'not': 'a list'},
      });
      addTearDown(server.close);
      await expectLater(
        fetchModuleCatalog(_hub(server)),
        throwsA(isA<FormatException>()),
      );
    },
  );

  test(
    'a hub URL without a host is refused before anything is asked',
    () async {
      await expectLater(
        fetchModuleCatalog('ws:///ws'),
        throwsA(
          isA<FormatException>().having(
            (e) => e.message,
            'message',
            'the hub URL needs a host',
          ),
        ),
      );
    },
  );

  test('a hub that does not list its modules at all cannot be read', () async {
    final server = await _serve({});
    addTearDown(server.close);
    await expectLater(
      fetchModuleCatalog(_hub(server)),
      throwsA(
        isA<HttpException>().having(
          (e) => e.message,
          'message',
          contains('404'),
        ),
      ),
    );
  });

  test('a package the hub fails to serve fails the read', () async {
    final server = await _serve({
      '/modules/': ['@edge-toolkit/et-ws-math1'],
      '/modules/@edge-toolkit/et-ws-math1/package.json':
          HttpStatus.internalServerError,
    });
    addTearDown(server.close);
    await expectLater(
      fetchModuleCatalog(_hub(server)),
      throwsA(isA<HttpException>()),
    );
  });

  test('a package that is not an object is left out', () async {
    final server = await _serve({
      '/modules/': ['@edge-toolkit/et-ws-math1'],
      '/modules/@edge-toolkit/et-ws-math1/package.json': '["m.js"]',
    });
    addTearDown(server.close);
    expect(await fetchModuleCatalog(_hub(server)), {
      RunnerKind.wasi: <String>[],
      RunnerKind.web: <String>[],
    });
  });
}

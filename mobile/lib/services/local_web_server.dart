// Experimental FFI boundary: only the bundled in-process Rust server.
import 'dart:convert';
import 'dart:ffi';
import 'dart:io';
import 'dart:isolate';

import 'package:ffi/ffi.dart';

const localWebOrigin = 'http://127.0.0.1:18787';
const localBootstrapRoute = '/__mobile/bootstrap';

/// Reject alternate hosts, ports, credentials, arbitrary schemes and redirects.
bool isLocalWebUri(Uri? uri) =>
    uri != null &&
    uri.scheme == 'http' &&
    uri.host == '127.0.0.1' &&
    uri.port == 18787 &&
    uri.userInfo.isEmpty;

class LocalWebSession {
  LocalWebSession._(this.origin, this.bootstrap);
  final Uri origin;
  final String bootstrap;

  factory LocalWebSession.parse(String payload) {
    final result = jsonDecode(payload);
    if (result is! Map<String, dynamic> ||
        result['ok'] != true ||
        result['origin'] != localWebOrigin ||
        result['bootstrap'] is! String ||
        !RegExp(r'^[0-9a-f]{64}$').hasMatch(result['bootstrap'] as String)) {
      throw const FormatException('本机服务启动响应无效');
    }
    return LocalWebSession._(
      Uri.parse(localWebOrigin),
      result['bootstrap'] as String,
    );
  }

  Uri get bootstrapUri => origin.replace(path: localBootstrapRoute);
}

typedef _StartNative = Pointer<Utf8> Function(Pointer<Utf8>);
typedef _StartDart = Pointer<Utf8> Function(Pointer<Utf8>);
typedef _FreeNative = Void Function(Pointer<Utf8>);
typedef _FreeDart = void Function(Pointer<Utf8>);
typedef _BoolNative = Bool Function();
typedef _BoolDart = bool Function();

DynamicLibrary _library() {
  if (Platform.isAndroid) {
    return DynamicLibrary.open('libopenbook_server.so');
  }
  if (Platform.isIOS) return DynamicLibrary.process();
  throw UnsupportedError('原生网页壳仅限 iOS / Android');
}

String _start(String root) {
  final library = _library();
  final start = library.lookupFunction<_StartNative, _StartDart>('ob_mobile_start');
  final free = library.lookupFunction<_FreeNative, _FreeDart>(
    'ob_mobile_string_free',
  );
  final health = library.lookupFunction<_BoolNative, _BoolDart>(
    'ob_mobile_health',
  );
  final stop = library.lookupFunction<_BoolNative, _BoolDart>('ob_mobile_stop');
  final path = root.toNativeUtf8();
  Pointer<Utf8> result = nullptr;
  var ownsService = false;
  try {
    result = start(path);
    if (result == nullptr) throw StateError('本机 Rust 服务未响应');
    final payload = result.toDartString();
    // Validate in the same isolate; never expose an invalid endpoint or ticket.
    final decoded = jsonDecode(payload);
    ownsService = decoded is Map && decoded['ok'] == true;
    LocalWebSession.parse(payload);
    if (!health()) throw StateError('本机 Rust 服务未启动');
    return payload;
  } catch (_) {
    if (ownsService) stop();
    rethrow;
  } finally {
    if (result != nullptr) free(result);
    malloc.free(path);
  }
}

bool _health() =>
    _library().lookupFunction<_BoolNative, _BoolDart>('ob_mobile_health')();

bool _stop() =>
    _library().lookupFunction<_BoolNative, _BoolDart>('ob_mobile_stop')();

class NativeLocalWebServer {
  const NativeLocalWebServer();

  Future<LocalWebSession> start(String root) async =>
      LocalWebSession.parse(await Isolate.run(() => _start(root)));

  Future<bool> healthy() => Isolate.run(_health);
  Future<bool> stop() => Isolate.run(_stop);
}

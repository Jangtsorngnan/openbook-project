// Opt-in experimental route; ordinary Flutter reader remains the default.
import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';
import 'package:webview_flutter/webview_flutter.dart';

import '../services/local_web_server.dart';
import '../services/local_web_assets.dart';

class LocalWebShell extends StatefulWidget {
  const LocalWebShell({super.key});

  @override
  State<LocalWebShell> createState() => _LocalWebShellState();
}

class _LocalWebShellState extends State<LocalWebShell>
    with WidgetsBindingObserver {
  final _server = const NativeLocalWebServer();
  WebViewController? _controller;
  bool _stopped = false;
  bool _ownsService = false;
  bool _starting = true;
  bool _failed = false;
  Future<void>? _boot;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _boot = _initialize();
  }

  Future<void> _initialize() async {
    try {
      // Deliberately independent of old Flutter private-library storage.
      // Migration is a later, explicit, validated operation.
      final support = await getApplicationSupportDirectory();
      final root = Directory(p.join(support.path, 'openbook-web-poc'));
      await root.create(recursive: true);
      await stageLocalWebAssets(root);
      await stageSyntheticBook(root);
      final session = await _server.start(root.path);
      _ownsService = true;
      if (!mounted || _stopped) {
        await _tryStop();
        return;
      }
      final controller = WebViewController();
      await controller.setJavaScriptMode(JavaScriptMode.unrestricted);
      await controller.setNavigationDelegate(
        NavigationDelegate(
          onNavigationRequest: (request) =>
              isLocalWebUri(Uri.tryParse(request.url))
                  ? NavigationDecision.navigate
                  : NavigationDecision.prevent,
          onPageStarted: (url) {
            if (!isLocalWebUri(Uri.tryParse(url))) {
              _fail();
            }
          },
          onWebResourceError: (error) {
            if (error.isForMainFrame == true) _fail();
          },
        ),
      );
      if (!mounted || _stopped) return;
      // Authorization header is used only on the explicit one-time bootstrap.
      // Rust validates the ticket and redirects to the root with a session
      // cookie. No query parameter, exposed JS channel or arbitrary file bridge.
      await controller.loadRequest(
        session.bootstrapUri,
        headers: {'X-OpenBook-Bootstrap': session.bootstrap},
      );
      if (!mounted || _stopped || _failed) return;
      setState(() {
        _controller = controller;
        _starting = false;
      });
    } catch (_) {
      // Deliberately do not print raw FFI payloads or bootstrap secrets.
      _fail();
    }
  }

  void _fail() {
    if (!mounted || _failed) return;
    setState(() {
      _failed = true;
      _starting = false;
      _controller = null;
    });
    unawaited(_tryStop());
  }

  Future<void> _tryStop() async {
    if (!_ownsService) return;
    _ownsService = false;
    try {
      await _server.stop();
    } catch (_) {
      // Missing experimental library is fail-closed.
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state != AppLifecycleState.resumed || _controller == null) return;
    unawaited(_verifyHealth());
  }

  Future<void> _verifyHealth() async {
    try {
      if (!await _server.healthy()) _fail();
    } catch (_) {
      _fail();
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _stopped = true;
    // Wait for startup to settle before stopping the bundled service.
    unawaited((_boot ?? Future<void>.value()).whenComplete(_tryStop));
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: const Text('Web 壳实验：仅测试书')),
    body: SafeArea(
      child: _failed
          ? const Center(
              child: Text('本机网页实验服务启动或连接失败。请使用普通原生版。'),
            )
          : _starting || _controller == null
          ? const Center(child: CircularProgressIndicator())
          : WebViewWidget(controller: _controller!),
    ),
  );
}

// Experimental only. The native view serves the packaged Web UI without TCP.
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';

import '../services/local_web_assets.dart';

const ipcViewType = 'dev.openbook/ipc_webview';
const _catalogMode = bool.fromEnvironment('OPENBOOK_WEB_CATALOG');

class LocalWebShell extends StatefulWidget {
  const LocalWebShell({super.key});

  @override
  State<LocalWebShell> createState() => _LocalWebShellState();
}

class _LocalWebShellState extends State<LocalWebShell> {
  Future<Directory>? _root;

  @override
  void initState() {
    super.initState();
    if (Platform.isAndroid || Platform.isIOS) _root = _stage();
  }

  Future<Directory> _stage() async {
    final support = await getApplicationSupportDirectory();
    // Never read or migrate the ordinary Flutter private library.
    final root = Directory(p.join(support.path,
        _catalogMode ? 'openbook-ipc-catalog' : 'openbook-ipc-poc'));
    await root.create(recursive: true);
    await stageLocalWebAssets(root);
    if (!_catalogMode) await stageSyntheticBook(root);
    return root;
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: const Text(_catalogMode
        ? '开放书库 · 订阅验证版' : 'Web 壳实验：仅测试书')),
    body: SafeArea(
      child: _root == null
          ? const Center(child: Text('原生 IPC 实验仅支持 Android 与 iOS。'))
          : FutureBuilder<Directory>(
              future: _root,
              builder: (context, snapshot) {
                if (snapshot.hasError) {
                  return const Center(child: Text('本机网页资源准备失败。请使用普通原生版。'));
                }
                if (!snapshot.hasData) {
                  return const Center(child: CircularProgressIndicator());
                }
                final args = {'root': snapshot.data!.path, 'catalog': _catalogMode};
                if (Platform.isIOS) {
                  return UiKitView(
                    viewType: ipcViewType,
                    creationParams: args,
                    creationParamsCodec: const StandardMessageCodec(),
                  );
                }
                return AndroidView(
                  viewType: ipcViewType,
                  creationParams: args,
                  creationParamsCodec: const StandardMessageCodec(),
                );
              },
            ),
    ),
  );
}

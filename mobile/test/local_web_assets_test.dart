import 'dart:io';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:openbook_mobile/screens/local_web_shell.dart';
import 'package:openbook_mobile/services/local_web_assets.dart';
import 'package:path/path.dart' as p;

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('asset staging is local and isolated from existing data', () async {
    final sandbox = await Directory.systemTemp.createTemp('openbook-ipc-');
    addTearDown(() => sandbox.delete(recursive: true));
    final original = File(p.join(sandbox.path, 'untouched.txt'));
    await original.writeAsString('preserve');
    await stageLocalWebAssets(sandbox);
    await stageSyntheticBook(sandbox);
    expect(await File(p.join(sandbox.path, 'web', 'index.html')).exists(), isTrue);
    expect(await File(p.join(sandbox.path, 'books', 'POC-demo', '数据', '原文', 'C001.json')).exists(), isTrue);
    await stageLocalWebAssets(sandbox);
    expect(await original.readAsString(), 'preserve');
  });

  testWidgets('unsupported platform never starts a local network server', (tester) async {
    if (Platform.isAndroid || Platform.isIOS) return;
    await tester.pumpWidget(const MaterialApp(home: LocalWebShell()));
    expect(find.text('原生 IPC 实验仅支持 Android 与 iOS。'), findsOneWidget);
  });
}

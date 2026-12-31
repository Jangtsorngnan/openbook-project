import 'package:flutter/material.dart';

import 'app.dart';
import 'screens/local_web_shell.dart';
import 'data/local_storage.dart';
import 'state/app_controller.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  if (const bool.fromEnvironment('OPENBOOK_WEB_SHELL')) {
    runApp(const MaterialApp(home: LocalWebShell()));
    return;
  }
  final storage = await LocalStorage.openDefault();
  final controller = AppController(storage: storage);
  await controller.initialize();
  runApp(OpenBookApp(controller: controller));
}

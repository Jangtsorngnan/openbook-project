import 'package:flutter/material.dart';

import 'app.dart';
import 'data/local_storage.dart';
import 'state/app_controller.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  final storage = await LocalStorage.openDefault();
  final controller = AppController(storage: storage);
  await controller.initialize();
  runApp(OpenBookApp(controller: controller));
}

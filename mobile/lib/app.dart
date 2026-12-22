import 'package:flutter/material.dart';

import 'screens/bookshelf_screen.dart';
import 'state/app_controller.dart';
import 'theme/app_theme.dart';

class OpenBookApp extends StatelessWidget {
  const OpenBookApp({
    super.key,
    required this.controller,
    this.fontFamily,
    this.homeOverride,
  });

  final AppController controller;
  final String? fontFamily;
  final Widget? homeOverride;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: controller,
      builder: (context, _) {
        final eink = controller.settings.einkMode;
        return MaterialApp(
          title: 'OpenBook',
          debugShowCheckedModeBanner: false,
          theme: OpenBookTheme.build(einkMode: eink, fontFamily: fontFamily),
          themeAnimationDuration: Duration.zero,
          scrollBehavior: eink ? const EinkScrollBehavior() : null,
          home: homeOverride ?? BookshelfScreen(controller: controller),
        );
      },
    );
  }
}

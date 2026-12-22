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
    final platformDispatcher = WidgetsBinding.instance.platformDispatcher;
    final systemHighContrast = platformDispatcher.accessibilityFeatures.highContrast;
    final systemReduceMotion =
        platformDispatcher.accessibilityFeatures.disableAnimations ||
        platformDispatcher.accessibilityFeatures.reduceMotion;

    return ListenableBuilder(
      listenable: controller,
      builder: (context, _) {
        final eink = controller.settings.einkMode || systemHighContrast;
        final disableAnimations = eink || systemReduceMotion;
        return MaterialApp(
          title: 'OpenBook',
          debugShowCheckedModeBanner: false,
          theme: OpenBookTheme.build(
            einkMode: eink,
            brightness: Brightness.light,
            disableAnimations: disableAnimations,
            fontFamily: fontFamily,
          ),
          darkTheme: OpenBookTheme.build(
            einkMode: eink,
            brightness: Brightness.dark,
            disableAnimations: disableAnimations,
            fontFamily: fontFamily,
          ),
          themeMode: eink ? ThemeMode.light : ThemeMode.system,
          themeAnimationDuration: Duration.zero,
          scrollBehavior: disableAnimations ? const EinkScrollBehavior() : null,
          home: homeOverride ?? BookshelfScreen(controller: controller),
        );
      },
    );
  }
}

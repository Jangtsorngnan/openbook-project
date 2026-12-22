import 'package:flutter/material.dart';

/// OpenBook 视觉系统：
/// - 暖纸浅色模式：#F9F7F2 底、深炭墨字、温润墨绿主色
/// - 深色暖炭模式：#1C1B18 底、#24231F 卡片、#EAE6DC 主字、#8E8A80 次字、#3A3833 细线框
/// - 软件墨水屏 / 系统高对比模式：纯白底 #FFFFFF、纯黑字 #000000、1px 纯黑线框、0 阴影、0 渐变、0 水波纹、0 路由动画
class OpenBookPalette {
  const OpenBookPalette({
    required this.background,
    required this.surface,
    required this.surfaceMuted,
    required this.ink,
    required this.inkSecondary,
    required this.accent,
    required this.accentForeground,
    required this.border,
    required this.highlightBg,
    required this.einkMode,
    this.isDark = false,
  });

  final Color background;
  final Color surface;
  final Color surfaceMuted;
  final Color ink;
  final Color inkSecondary;
  final Color accent;
  final Color accentForeground;
  final Color border;
  final Color highlightBg;
  final bool einkMode;
  final bool isDark;

  static const OpenBookPalette warmPaper = OpenBookPalette(
    background: Color(0xFFF9F7F2),
    surface: Color(0xFFFFFFFF),
    surfaceMuted: Color(0xFFF1ECE1),
    ink: Color(0xFF23201B),
    inkSecondary: Color(0xFF665E52),
    accent: Color(0xFF2F5D50),
    accentForeground: Color(0xFFFFFFFF),
    border: Color(0xFFE3DCCB),
    highlightBg: Color(0xFFF7E5A3),
    einkMode: false,
    isDark: false,
  );

  static const OpenBookPalette darkWarmCharcoal = OpenBookPalette(
    background: Color(0xFF1C1B18),
    surface: Color(0xFF24231F),
    surfaceMuted: Color(0xFF2B2A25),
    ink: Color(0xFFEAE6DC),
    inkSecondary: Color(0xFF8E8A80),
    accent: Color(0xFFD8D1BE),
    accentForeground: Color(0xFF1C1B18),
    border: Color(0xFF3A3833),
    highlightBg: Color(0xFF4B4330),
    einkMode: false,
    isDark: true,
  );

  static const OpenBookPalette eink = OpenBookPalette(
    background: Color(0xFFFFFFFF),
    surface: Color(0xFFFFFFFF),
    surfaceMuted: Color(0xFFFFFFFF),
    ink: Color(0xFF000000),
    inkSecondary: Color(0xFF000000),
    accent: Color(0xFF000000),
    accentForeground: Color(0xFFFFFFFF),
    border: Color(0xFF000000),
    highlightBg: Color(0xFF000000),
    einkMode: true,
    isDark: false,
  );

  static OpenBookPalette of(
    bool einkMode, {
    Brightness brightness = Brightness.light,
  }) {
    if (einkMode) return eink;
    return brightness == Brightness.dark ? darkWarmCharcoal : warmPaper;
  }

  /// 综合软件墨水屏开关、系统无障碍高对比与当前亮暗色主题解析色板。
  static OpenBookPalette resolve(
    BuildContext context, {
    required bool einkMode,
  }) {
    final highContrast =
        einkMode || (MediaQuery.maybeHighContrastOf(context) ?? false);
    if (highContrast) return eink;
    return of(false, brightness: Theme.of(context).brightness);
  }
}

class ZeroDurationPageTransitionsBuilder extends PageTransitionsBuilder {
  const ZeroDurationPageTransitionsBuilder();

  @override
  Widget buildTransitions<T>(
    PageRoute<T> route,
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
    Widget child,
  ) {
    return child;
  }
}

class EinkScrollBehavior extends MaterialScrollBehavior {
  const EinkScrollBehavior();

  @override
  ScrollPhysics getScrollPhysics(BuildContext context) {
    return const ClampingScrollPhysics();
  }

  @override
  Widget buildOverscrollIndicator(
    BuildContext context,
    Widget child,
    ScrollableDetails details,
  ) {
    return child;
  }
}

class ZeroDurationPageRoute<T> extends PageRoute<T> {
  ZeroDurationPageRoute({
    required this.builder,
    super.settings,
  });

  final WidgetBuilder builder;

  @override
  Color? get barrierColor => null;

  @override
  String? get barrierLabel => null;

  @override
  bool get maintainState => true;

  @override
  Duration get transitionDuration => Duration.zero;

  @override
  Duration get reverseTransitionDuration => Duration.zero;

  @override
  Widget buildPage(
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
  ) {
    return builder(context);
  }
}

class OpenBookTheme {
  static const PageTransitionsTheme _zeroTransitions = PageTransitionsTheme(
    builders: <TargetPlatform, PageTransitionsBuilder>{
      TargetPlatform.android: ZeroDurationPageTransitionsBuilder(),
      TargetPlatform.iOS: ZeroDurationPageTransitionsBuilder(),
      TargetPlatform.macOS: ZeroDurationPageTransitionsBuilder(),
      TargetPlatform.windows: ZeroDurationPageTransitionsBuilder(),
      TargetPlatform.linux: ZeroDurationPageTransitionsBuilder(),
      TargetPlatform.fuchsia: ZeroDurationPageTransitionsBuilder(),
    },
  );

  static Route<T> route<T>({
    required bool einkMode,
    bool disableAnimations = false,
    required WidgetBuilder builder,
  }) {
    if (einkMode || disableAnimations) {
      return ZeroDurationPageRoute<T>(builder: builder);
    }
    return MaterialPageRoute<T>(builder: builder);
  }

  static ThemeData build({
    required bool einkMode,
    Brightness brightness = Brightness.light,
    bool disableAnimations = false,
    String? fontFamily,
  }) {
    final palette = OpenBookPalette.of(einkMode, brightness: brightness);
    if (einkMode) {
      return _buildEinkTheme(palette, fontFamily: fontFamily);
    }
    return _buildEditorialTheme(
      palette,
      brightness: brightness,
      disableAnimations: disableAnimations,
      fontFamily: fontFamily,
    );
  }

  static ThemeData _buildEditorialTheme(
    OpenBookPalette palette, {
    required Brightness brightness,
    required bool disableAnimations,
    String? fontFamily,
  }) {
    final isDark = brightness == Brightness.dark;
    final scheme = ColorScheme(
      brightness: brightness,
      primary: palette.accent,
      onPrimary: palette.accentForeground,
      secondary: isDark ? const Color(0xFF8E8A80) : const Color(0xFF8B6F47),
      onSecondary: isDark ? const Color(0xFF1C1B18) : Colors.white,
      error: isDark ? const Color(0xFFE07A6B) : const Color(0xFFB3261E),
      onError: isDark ? const Color(0xFF1C1B18) : Colors.white,
      surface: palette.surface,
      onSurface: palette.ink,
      outline: palette.border,
    );

    return ThemeData(
      useMaterial3: true,
      brightness: brightness,
      fontFamily: fontFamily,
      colorScheme: scheme,
      scaffoldBackgroundColor: palette.background,
      canvasColor: palette.background,
      cardColor: palette.surface,
      dividerColor: palette.border,
      splashFactory: disableAnimations ? NoSplash.splashFactory : null,
      pageTransitionsTheme: disableAnimations ? _zeroTransitions : null,
      appBarTheme: AppBarTheme(
        backgroundColor: palette.background,
        foregroundColor: palette.ink,
        elevation: 0,
        scrolledUnderElevation: 0,
        surfaceTintColor: Colors.transparent,
        centerTitle: false,
        titleTextStyle: TextStyle(
          fontFamily: fontFamily,
          color: palette.ink,
          fontSize: 19,
          fontWeight: FontWeight.w700,
          letterSpacing: 0.2,
        ),
      ),
      cardTheme: CardThemeData(
        color: palette.surface,
        elevation: 0,
        shadowColor: Colors.transparent,
        surfaceTintColor: Colors.transparent,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(12),
          side: BorderSide(color: palette.border, width: 1),
        ),
      ),
      chipTheme: ChipThemeData(
        backgroundColor: palette.surface,
        selectedColor: palette.accent,
        labelStyle: TextStyle(
          fontFamily: fontFamily,
          fontSize: 13,
          color: palette.ink,
        ),
        secondaryLabelStyle: TextStyle(
          fontFamily: fontFamily,
          fontSize: 13,
          color: palette.accentForeground,
          fontWeight: FontWeight.w600,
        ),
        side: BorderSide(color: palette.border, width: 1),
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(20),
        ),
        showCheckmark: false,
        elevation: 0,
        pressElevation: 0,
      ),
      inputDecorationTheme: InputDecorationTheme(
        filled: true,
        fillColor: palette.surface,
        labelStyle: TextStyle(color: palette.inkSecondary),
        hintStyle: TextStyle(color: palette.inkSecondary),
        contentPadding: const EdgeInsets.symmetric(
          horizontal: 14,
          vertical: 12,
        ),
        border: OutlineInputBorder(
          borderRadius: BorderRadius.circular(10),
          borderSide: BorderSide(color: palette.border),
        ),
        enabledBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(10),
          borderSide: BorderSide(color: palette.border),
        ),
        focusedBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(10),
          borderSide: BorderSide(color: palette.accent, width: 1.5),
        ),
      ),
      filledButtonTheme: FilledButtonThemeData(
        style: FilledButton.styleFrom(
          backgroundColor: palette.accent,
          foregroundColor: palette.accentForeground,
          elevation: 0,
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(10),
          ),
        ),
      ),
      outlinedButtonTheme: OutlinedButtonThemeData(
        style: OutlinedButton.styleFrom(
          foregroundColor: palette.ink,
          side: BorderSide(color: palette.border),
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(10),
          ),
        ),
      ),
      dialogTheme: DialogThemeData(
        backgroundColor: palette.surface,
        elevation: 0,
        surfaceTintColor: Colors.transparent,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(14),
          side: BorderSide(color: palette.border),
        ),
      ),
      bottomSheetTheme: BottomSheetThemeData(
        backgroundColor: palette.surface,
        surfaceTintColor: Colors.transparent,
        elevation: 0,
      ),
      drawerTheme: DrawerThemeData(
        backgroundColor: palette.surface,
        surfaceTintColor: Colors.transparent,
        elevation: 0,
      ),
      snackBarTheme: SnackBarThemeData(
        backgroundColor: isDark ? const Color(0xFF31302B) : palette.ink,
        contentTextStyle: TextStyle(
          fontFamily: fontFamily,
          color: isDark ? palette.ink : Colors.white,
        ),
        behavior: SnackBarBehavior.floating,
      ),
    );
  }

  static ThemeData _buildEinkTheme(
    OpenBookPalette palette, {
    String? fontFamily,
  }) {
    const pureWhite = Color(0xFFFFFFFF);
    const pureBlack = Color(0xFF000000);

    const scheme = ColorScheme(
      brightness: Brightness.light,
      primary: pureBlack,
      onPrimary: pureWhite,
      secondary: pureBlack,
      onSecondary: pureWhite,
      error: pureBlack,
      onError: pureWhite,
      surface: pureWhite,
      onSurface: pureBlack,
      outline: pureBlack,
    );

    return ThemeData(
      useMaterial3: true,
      fontFamily: fontFamily,
      colorScheme: scheme,
      scaffoldBackgroundColor: pureWhite,
      canvasColor: pureWhite,
      cardColor: pureWhite,
      dividerColor: pureBlack,
      shadowColor: Colors.transparent,
      splashFactory: NoSplash.splashFactory,
      splashColor: Colors.transparent,
      highlightColor: Colors.transparent,
      hoverColor: Colors.transparent,
      focusColor: Colors.transparent,
      pageTransitionsTheme: _zeroTransitions,
      appBarTheme: AppBarTheme(
        backgroundColor: pureWhite,
        foregroundColor: pureBlack,
        elevation: 0,
        scrolledUnderElevation: 0,
        shadowColor: Colors.transparent,
        surfaceTintColor: Colors.transparent,
        centerTitle: false,
        titleTextStyle: TextStyle(
          fontFamily: fontFamily,
          color: pureBlack,
          fontSize: 19,
          fontWeight: FontWeight.w700,
        ),
      ),
      cardTheme: const CardThemeData(
        color: pureWhite,
        elevation: 0,
        shadowColor: Colors.transparent,
        surfaceTintColor: Colors.transparent,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.zero,
          side: BorderSide(color: pureBlack, width: 1),
        ),
      ),
      chipTheme: ChipThemeData(
        backgroundColor: pureWhite,
        selectedColor: pureBlack,
        labelStyle: TextStyle(
          fontFamily: fontFamily,
          fontSize: 13,
          color: pureBlack,
          fontWeight: FontWeight.w600,
        ),
        secondaryLabelStyle: TextStyle(
          fontFamily: fontFamily,
          fontSize: 13,
          color: pureWhite,
          fontWeight: FontWeight.w700,
        ),
        side: const BorderSide(color: pureBlack, width: 1),
        shape: const RoundedRectangleBorder(borderRadius: BorderRadius.zero),
        showCheckmark: false,
        elevation: 0,
        pressElevation: 0,
      ),
      inputDecorationTheme: const InputDecorationTheme(
        filled: true,
        fillColor: pureWhite,
        contentPadding: EdgeInsets.symmetric(horizontal: 12, vertical: 11),
        border: OutlineInputBorder(
          borderRadius: BorderRadius.zero,
          borderSide: BorderSide(color: pureBlack, width: 1),
        ),
        enabledBorder: OutlineInputBorder(
          borderRadius: BorderRadius.zero,
          borderSide: BorderSide(color: pureBlack, width: 1),
        ),
        focusedBorder: OutlineInputBorder(
          borderRadius: BorderRadius.zero,
          borderSide: BorderSide(color: pureBlack, width: 2),
        ),
      ),
      filledButtonTheme: FilledButtonThemeData(
        style: FilledButton.styleFrom(
          backgroundColor: pureBlack,
          foregroundColor: pureWhite,
          elevation: 0,
          shadowColor: Colors.transparent,
          splashFactory: NoSplash.splashFactory,
          animationDuration: Duration.zero,
          shape: const RoundedRectangleBorder(
            borderRadius: BorderRadius.zero,
            side: BorderSide(color: pureBlack, width: 1),
          ),
        ),
      ),
      outlinedButtonTheme: OutlinedButtonThemeData(
        style: OutlinedButton.styleFrom(
          foregroundColor: pureBlack,
          backgroundColor: pureWhite,
          elevation: 0,
          shadowColor: Colors.transparent,
          splashFactory: NoSplash.splashFactory,
          animationDuration: Duration.zero,
          side: const BorderSide(color: pureBlack, width: 1),
          shape: const RoundedRectangleBorder(borderRadius: BorderRadius.zero),
        ),
      ),
      textButtonTheme: TextButtonThemeData(
        style: TextButton.styleFrom(
          foregroundColor: pureBlack,
          splashFactory: NoSplash.splashFactory,
          animationDuration: Duration.zero,
        ),
      ),
      iconButtonTheme: IconButtonThemeData(
        style: IconButton.styleFrom(
          foregroundColor: pureBlack,
          splashFactory: NoSplash.splashFactory,
          highlightColor: Colors.transparent,
        ),
      ),
      switchTheme: SwitchThemeData(
        thumbColor: WidgetStateProperty.resolveWith((states) {
          return states.contains(WidgetState.selected) ? pureWhite : pureBlack;
        }),
        trackColor: WidgetStateProperty.resolveWith((states) {
          return states.contains(WidgetState.selected) ? pureBlack : pureWhite;
        }),
        trackOutlineColor: const WidgetStatePropertyAll<Color>(pureBlack),
        trackOutlineWidth: const WidgetStatePropertyAll<double>(1.5),
      ),
      sliderTheme: const SliderThemeData(
        activeTrackColor: pureBlack,
        inactiveTrackColor: pureWhite,
        thumbColor: pureBlack,
        overlayShape: RoundSliderOverlayShape(overlayRadius: 0),
        trackHeight: 2,
      ),
      dialogTheme: const DialogThemeData(
        backgroundColor: pureWhite,
        elevation: 0,
        shadowColor: Colors.transparent,
        surfaceTintColor: Colors.transparent,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.zero,
          side: BorderSide(color: pureBlack, width: 1.5),
        ),
      ),
      drawerTheme: const DrawerThemeData(
        backgroundColor: pureWhite,
        elevation: 0,
        shadowColor: Colors.transparent,
        surfaceTintColor: Colors.transparent,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.zero,
          side: BorderSide(color: pureBlack, width: 1),
        ),
      ),
      snackBarTheme: SnackBarThemeData(
        backgroundColor: pureBlack,
        elevation: 0,
        contentTextStyle: TextStyle(fontFamily: fontFamily, color: pureWhite),
        shape: const RoundedRectangleBorder(borderRadius: BorderRadius.zero),
      ),
      dividerTheme: const DividerThemeData(
        color: pureBlack,
        thickness: 1,
        space: 1,
      ),
    );
  }
}

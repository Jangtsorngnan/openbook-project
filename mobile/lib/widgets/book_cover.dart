import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter_svg/flutter_svg.dart';

import '../models/book_models.dart';
import '../theme/app_theme.dart';

enum _ClothCoverPattern {
  spiralTriangle,
  waveRibbon,
  concentricRings,
  archCurves,
}

class _ClothStyle {
  const _ClothStyle(this.baseColor, this.pattern);

  final Color baseColor;
  final _ClothCoverPattern pattern;
}

/// 书架封面组件（8:11 竖版精装比例）：
/// - 正常模式：优先显示 `数据/资源/封面.{jpg,png,webp,svg}`，缺图时套用经典 4 色布面几何线条封面
///   （深青灰蓝 `#314866`、暖陶土红 `#8E513F`、松林深绿 `#34574B`、暖赭古铜 `#826A41`）
/// - 软件墨水屏 / 系统高对比模式：自动切换纯黑白高对比几何线框封面，零色彩干扰
class BookCoverWidget extends StatelessWidget {
  const BookCoverWidget({
    super.key,
    required this.book,
    required this.einkMode,
    this.patternIndex,
    this.width,
    this.height,
  });

  final BookSummary book;
  final bool einkMode;
  final int? patternIndex;
  final double? width;
  final double? height;

  static const List<_ClothStyle> _clothStyles = <_ClothStyle>[
    _ClothStyle(Color(0xFF314866), _ClothCoverPattern.spiralTriangle),
    _ClothStyle(Color(0xFF8E513F), _ClothCoverPattern.waveRibbon),
    _ClothStyle(Color(0xFF34574B), _ClothCoverPattern.concentricRings),
    _ClothStyle(Color(0xFF826A41), _ClothCoverPattern.archCurves),
  ];

  _ClothStyle get _resolvedStyle {
    final idx =
        (patternIndex ?? book.title.hashCode.abs()) % _clothStyles.length;
    return _clothStyles[idx];
  }

  @override
  Widget build(BuildContext context) {
    final highContrast =
        einkMode || (MediaQuery.maybeHighContrastOf(context) ?? false);
    final palette = OpenBookPalette.resolve(context, einkMode: highContrast);

    Widget child;
    if (highContrast) {
      child = _buildEinkWireframeCover(_resolvedStyle);
    } else if (book.coverPath != null && File(book.coverPath!).existsSync()) {
      child = _buildImageCover(File(book.coverPath!), palette);
    } else {
      child = _buildClothHardcover(_resolvedStyle);
    }

    if (width != null || height != null) {
      return SizedBox(width: width, height: height, child: child);
    }
    return AspectRatio(aspectRatio: 8 / 11, child: child);
  }

  Widget _buildImageCover(File file, OpenBookPalette palette) {
    final isSvg = file.path.toLowerCase().endsWith('.svg');
    return ClipRRect(
      borderRadius: BorderRadius.circular(5),
      child: Container(
        decoration: BoxDecoration(
          border: Border.all(color: palette.border),
          borderRadius: BorderRadius.circular(5),
        ),
        child: isSvg
            ? SvgPicture.file(file, fit: BoxFit.cover)
            : Image.file(
                file,
                fit: BoxFit.cover,
                errorBuilder: (_, _, _) => _buildClothHardcover(_resolvedStyle),
              ),
      ),
    );
  }

  Widget _buildClothHardcover(_ClothStyle style) {
    const lineColor = Color(0xFFD8D1BE);
    return ClipRRect(
      borderRadius: BorderRadius.circular(4),
      child: Stack(
        fit: StackFit.expand,
        children: <Widget>[
          DecoratedBox(
            decoration: BoxDecoration(
              color: style.baseColor,
              gradient: LinearGradient(
                begin: Alignment.topLeft,
                end: Alignment.bottomRight,
                colors: <Color>[
                  Color.lerp(style.baseColor, Colors.white, 0.05)!,
                  style.baseColor,
                  Color.lerp(style.baseColor, Colors.black, 0.14)!,
                ],
              ),
            ),
          ),
          CustomPaint(
            painter: _GeometricCoverPainter(
              pattern: style.pattern,
              strokeColor: lineColor.withValues(alpha: 0.72),
              strokeWidth: 0.9,
            ),
          ),
          Positioned(
            left: 0,
            top: 0,
            bottom: 0,
            width: 18,
            child: IgnorePointer(
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  Container(
                    width: 8,
                    decoration: BoxDecoration(
                      gradient: LinearGradient(
                        colors: <Color>[
                          Colors.black.withValues(alpha: 0.24),
                          Colors.black.withValues(alpha: 0.06),
                        ],
                      ),
                    ),
                  ),
                  Container(
                    width: 1.2,
                    color: Colors.black.withValues(alpha: 0.28),
                  ),
                  Container(
                    width: 1.0,
                    color: Colors.white.withValues(alpha: 0.14),
                  ),
                  const Expanded(child: SizedBox.shrink()),
                ],
              ),
            ),
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(18, 16, 12, 12),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text(
                  book.title,
                  maxLines: 3,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(
                    fontSize: 15,
                    height: 1.32,
                    fontWeight: FontWeight.w600,
                    color: Color(0xFFF4F1EA),
                    letterSpacing: 0.15,
                  ),
                ),
                const Spacer(),
                if (book.author.isNotEmpty)
                  Text(
                    book.author,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontSize: 10.5,
                      fontWeight: FontWeight.w400,
                      color: lineColor.withValues(alpha: 0.88),
                    ),
                  ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildEinkWireframeCover(_ClothStyle style) {
    return Container(
      decoration: BoxDecoration(
        color: Colors.white,
        border: Border.all(color: Colors.black, width: 1.4),
      ),
      child: Stack(
        fit: StackFit.expand,
        children: <Widget>[
          CustomPaint(
            painter: _GeometricCoverPainter(
              pattern: style.pattern,
              strokeColor: Colors.black,
              strokeWidth: 0.85,
            ),
          ),
          Positioned(
            left: 9,
            top: 0,
            bottom: 0,
            width: 1,
            child: Container(color: Colors.black),
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 14, 10, 10),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Container(
                  color: Colors.white,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 2,
                    vertical: 1,
                  ),
                  child: Text(
                    book.title,
                    maxLines: 3,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(
                      fontSize: 14.5,
                      height: 1.28,
                      fontWeight: FontWeight.w700,
                      color: Colors.black,
                    ),
                  ),
                ),
                const Spacer(),
                if (book.author.isNotEmpty)
                  Container(
                    color: Colors.white,
                    padding: const EdgeInsets.symmetric(horizontal: 2),
                    child: Text(
                      book.author,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(
                        fontSize: 10.5,
                        fontWeight: FontWeight.w600,
                        color: Colors.black,
                      ),
                    ),
                  ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _GeometricCoverPainter extends CustomPainter {
  const _GeometricCoverPainter({
    required this.pattern,
    required this.strokeColor,
    required this.strokeWidth,
  });

  final _ClothCoverPattern pattern;
  final Color strokeColor;
  final double strokeWidth;

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()
      ..color = strokeColor
      ..style = PaintingStyle.stroke
      ..strokeWidth = strokeWidth
      ..isAntiAlias = true;

    switch (pattern) {
      case _ClothCoverPattern.spiralTriangle:
        _paintSpiralTriangle(canvas, size, paint);
        break;
      case _ClothCoverPattern.waveRibbon:
        _paintWaveRibbon(canvas, size, paint);
        break;
      case _ClothCoverPattern.concentricRings:
        _paintConcentricRings(canvas, size, paint);
        break;
      case _ClothCoverPattern.archCurves:
        _paintArchCurves(canvas, size, paint);
        break;
    }
  }

  void _paintSpiralTriangle(Canvas canvas, Size size, Paint paint) {
    final cx = size.width * 0.54;
    final cy = size.height * 0.62;
    final radius = size.width * 0.36;

    var p1 = Offset(cx, cy - radius * 1.05);
    var p2 = Offset(cx - radius * 0.98, cy + radius * 0.72);
    var p3 = Offset(cx + radius * 0.98, cy + radius * 0.72);

    const steps = 19;
    const t = 0.088;
    for (var i = 0; i < steps; i++) {
      final path = Path()
        ..moveTo(p1.dx, p1.dy)
        ..lineTo(p2.dx, p2.dy)
        ..lineTo(p3.dx, p3.dy)
        ..close();
      canvas.drawPath(path, paint);

      final n1 = Offset.lerp(p1, p2, t)!;
      final n2 = Offset.lerp(p2, p3, t)!;
      final n3 = Offset.lerp(p3, p1, t)!;
      p1 = n1;
      p2 = n2;
      p3 = n3;
    }
  }

  void _paintWaveRibbon(Canvas canvas, Size size, Paint paint) {
    const count = 14;
    final baseY = size.height * 0.58;
    final amp = size.height * 0.135;

    for (var i = 0; i < count; i++) {
      final yOffset = (i - count / 2) * 3.4;
      final phase = i * 0.075;
      final path = Path();
      const samples = 48;
      for (var s = 0; s <= samples; s++) {
        final u = s / samples;
        final x = size.width * (-0.02 + u * 1.06);
        final y =
            baseY +
            yOffset +
            math.sin(u * math.pi * 1.95 - 0.55 + phase) * amp +
            (u - 0.5) * size.height * 0.12;
        if (s == 0) {
          path.moveTo(x, y);
        } else {
          path.lineTo(x, y);
        }
      }
      canvas.drawPath(path, paint);
    }
  }

  void _paintConcentricRings(Canvas canvas, Size size, Paint paint) {
    final baseCx = size.width * 0.53;
    final baseCy = size.height * 0.67;
    final maxR = size.width * 0.34;
    const rings = 13;

    for (var i = 0; i < rings; i++) {
      final frac = 1.0 - (i / rings) * 0.78;
      final r = maxR * frac;
      final cx = baseCx - i * 0.6;
      final cy = baseCy + i * 0.85;
      canvas.drawCircle(Offset(cx, cy), r, paint);
    }
  }

  void _paintArchCurves(Canvas canvas, Size size, Paint paint) {
    const arches = 13;
    final bottomY = size.height * 1.03;

    for (var i = 0; i < arches; i++) {
      final inset = i * 3.2;
      final left = size.width * 0.22 + inset * 0.92;
      final right = size.width * 0.88 - inset * 0.48;
      if (right - left < 16) break;
      final topY = size.height * 0.46 + inset * 0.95;
      final archRadius = (right - left) / 2;
      final springY = topY + archRadius;

      final path = Path()
        ..moveTo(left, bottomY)
        ..lineTo(left, springY)
        ..arcToPoint(
          Offset(right, springY),
          radius: Radius.circular(archRadius),
          clockwise: true,
        )
        ..lineTo(right, bottomY);
      canvas.drawPath(path, paint);
    }
  }

  @override
  bool shouldRepaint(covariant _GeometricCoverPainter oldDelegate) {
    return oldDelegate.pattern != pattern ||
        oldDelegate.strokeColor != strokeColor ||
        oldDelegate.strokeWidth != strokeWidth;
  }
}

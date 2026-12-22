import 'package:flutter/material.dart';

import '../models/book_models.dart';
import '../models/reader_models.dart';

class PaginatedSlice {
  const PaginatedSlice({
    required this.blocks,
    required this.pageIndex,
  });

  final List<TextBlock> blocks;
  final int pageIndex;
}

/// 根据当前视口尺寸、字号、行距与阅读模式，将章节段落切分为适配单屏的分页列表。
class EinkPaginator {
  const EinkPaginator._();

  static List<PaginatedSlice> paginate({
    required List<TextBlock> blocks,
    required double maxWidth,
    required double maxHeight,
    required double fontSize,
    required double lineHeight,
    required ReadingMode readingMode,
    bool sideBySide = false,
    String? fontFamily,
  }) {
    if (blocks.isEmpty) {
      return const <PaginatedSlice>[
        PaginatedSlice(blocks: <TextBlock>[], pageIndex: 0),
      ];
    }

    final usableWidth = (maxWidth - 4).clamp(120.0, 2000.0);
    final usableHeight = (maxHeight - 8).clamp(120.0, 4000.0);

    final pages = <List<TextBlock>>[];
    var current = <TextBlock>[];
    var currentHeight = 0.0;

    for (final block in blocks) {
      final estimated = _estimateBlockHeight(
        block: block,
        maxWidth: usableWidth,
        fontSize: fontSize,
        lineHeight: lineHeight,
        readingMode: readingMode,
        sideBySide: sideBySide,
        fontFamily: fontFamily,
      );

      if (current.isNotEmpty && currentHeight + estimated > usableHeight) {
        pages.add(current);
        current = <TextBlock>[block];
        currentHeight = estimated;
      } else {
        current.add(block);
        currentHeight += estimated;
      }
    }

    if (current.isNotEmpty) {
      pages.add(current);
    }

    return <PaginatedSlice>[
      for (var i = 0; i < pages.length; i++)
        PaginatedSlice(blocks: pages[i], pageIndex: i),
    ];
  }

  /// 查找指定段落 ID 所在页码，用于搜索直达与恢复阅读进度。
  static int findPageForBlock(List<PaginatedSlice> pages, String? blockId) {
    if (blockId == null || blockId.isEmpty) return 0;
    for (var i = 0; i < pages.length; i++) {
      if (pages[i].blocks.any((b) => b.id == blockId)) {
        return i;
      }
    }
    return 0;
  }

  static double _estimateBlockHeight({
    required TextBlock block,
    required double maxWidth,
    required double fontSize,
    required double lineHeight,
    required ReadingMode readingMode,
    required bool sideBySide,
    String? fontFamily,
  }) {
    if (block.kind == BlockKind.gap) return 24.0;
    if (block.kind == BlockKind.figure) return 230.0;

    final isHeading = block.kind == BlockKind.heading;
    final effectiveSize = isHeading
        ? fontSize + (block.level <= 1 ? 6 : 3)
        : (block.kind == BlockKind.note || block.kind == BlockKind.caption)
            ? (fontSize - 2).clamp(12.0, 26.0)
            : fontSize;

    final primaryStyle = TextStyle(
      fontFamily: fontFamily,
      fontSize: effectiveSize,
      height: lineHeight,
      fontWeight: isHeading ? FontWeight.w700 : FontWeight.w400,
    );

    final secondaryStyle = TextStyle(
      fontFamily: fontFamily,
      fontSize: (effectiveSize - 1.5).clamp(12.0, 26.0),
      height: lineHeight,
    );

    double measureText(String text, TextStyle style, double width) {
      if (text.trim().isEmpty) return 0;
      final painter = TextPainter(
        text: TextSpan(text: text, style: style),
        textDirection: TextDirection.ltr,
      )..layout(maxWidth: width);
      return painter.height;
    }

    const blockSpacing = 18.0;
    final innerWidth =
        block.kind == BlockKind.quote ? (maxWidth - 20).clamp(80.0, maxWidth) : maxWidth;

    switch (readingMode) {
      case ReadingMode.translation:
        return measureText(block.displayTranslation, primaryStyle, innerWidth) +
            blockSpacing;
      case ReadingMode.original:
        return measureText(block.sourceText, primaryStyle, innerWidth) +
            blockSpacing;
      case ReadingMode.bilingual:
        if (!block.hasTranslation || block.translatedText == block.sourceText) {
          return measureText(block.displayTranslation, primaryStyle, innerWidth) +
              blockSpacing;
        }
        if (sideBySide) {
          final colWidth = ((innerWidth - 20) / 2).clamp(80.0, innerWidth);
          final h1 = measureText(block.displayTranslation, primaryStyle, colWidth);
          final h2 = measureText(block.sourceText, secondaryStyle, colWidth);
          return (h1 > h2 ? h1 : h2) + blockSpacing + 8;
        }
        final h1 = measureText(block.displayTranslation, primaryStyle, innerWidth);
        final h2 = measureText(block.sourceText, secondaryStyle, innerWidth);
        return h1 + h2 + 10 + blockSpacing;
    }
  }
}

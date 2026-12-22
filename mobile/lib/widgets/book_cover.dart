import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_svg/flutter_svg.dart';

import '../models/book_models.dart';
import '../theme/app_theme.dart';

/// 书架封面组件（8:11 竖版比例）：
/// - 正常模式：优先显示 `数据/资源/封面.{jpg,png,webp,svg}`，缺图时套用温润纸张排版封面
/// - 软件墨水屏模式：自动切换为纯黑白高对比线框排版封面，零色彩干扰
class BookCoverWidget extends StatelessWidget {
  const BookCoverWidget({
    super.key,
    required this.book,
    required this.einkMode,
    this.width,
    this.height,
  });

  final BookSummary book;
  final bool einkMode;
  final double? width;
  final double? height;

  static const List<Color> _coverAccents = <Color>[
    Color(0xFF2F5D50),
    Color(0xFF6B4F3B),
    Color(0xFF394F6B),
    Color(0xFF6E3B4B),
    Color(0xFF4A5D3F),
    Color(0xFF534866),
  ];

  @override
  Widget build(BuildContext context) {
    Widget child;
    if (einkMode) {
      child = _buildEinkWireframeCover();
    } else if (book.coverPath != null && File(book.coverPath!).existsSync()) {
      child = _buildImageCover(File(book.coverPath!));
    } else {
      child = _buildWarmTypographicCover();
    }

    if (width != null || height != null) {
      return SizedBox(width: width, height: height, child: child);
    }
    return AspectRatio(aspectRatio: 8 / 11, child: child);
  }

  Widget _buildImageCover(File file) {
    final isSvg = file.path.toLowerCase().endsWith('.svg');
    return ClipRRect(
      borderRadius: BorderRadius.circular(8),
      child: Container(
        decoration: BoxDecoration(
          border: Border.all(color: OpenBookPalette.warmPaper.border),
          borderRadius: BorderRadius.circular(8),
        ),
        child: isSvg
            ? SvgPicture.file(file, fit: BoxFit.cover)
            : Image.file(
                file,
                fit: BoxFit.cover,
                errorBuilder: (_, _, _) => _buildWarmTypographicCover(),
              ),
      ),
    );
  }

  Widget _buildWarmTypographicCover() {
    final accent =
        _coverAccents[book.title.hashCode.abs() % _coverAccents.length];
    final editionLabel =
        book.defaultEdition.isNotEmpty ? book.defaultEdition : '原文';

    return Container(
      decoration: BoxDecoration(
        color: const Color(0xFFF3EEE2),
        borderRadius: BorderRadius.circular(8),
        border: Border.all(color: const Color(0xFFD8CEBC), width: 1),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Container(
            width: 8,
            decoration: BoxDecoration(
              color: accent,
              borderRadius: const BorderRadius.only(
                topLeft: Radius.circular(7),
                bottomLeft: Radius.circular(7),
              ),
            ),
          ),
          Expanded(
            child: Padding(
              padding: const EdgeInsets.fromLTRB(10, 12, 10, 10),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Row(
                    mainAxisAlignment: MainAxisAlignment.spaceBetween,
                    children: <Widget>[
                      Text(
                        'OPENBOOK',
                        style: TextStyle(
                          fontSize: 8.5,
                          fontWeight: FontWeight.w700,
                          letterSpacing: 1.0,
                          color: accent,
                        ),
                      ),
                      Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 5,
                          vertical: 1.5,
                        ),
                        decoration: BoxDecoration(
                          color: accent.withValues(alpha: 0.12),
                          borderRadius: BorderRadius.circular(4),
                        ),
                        child: Text(
                          editionLabel,
                          style: TextStyle(
                            fontSize: 9,
                            fontWeight: FontWeight.w700,
                            color: accent,
                          ),
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 10),
                  Expanded(
                    child: Text(
                      book.title,
                      maxLines: 3,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(
                        fontSize: 15,
                        height: 1.3,
                        fontWeight: FontWeight.w700,
                        color: Color(0xFF23201B),
                      ),
                    ),
                  ),
                  Divider(color: accent.withValues(alpha: 0.25), height: 10),
                  Text(
                    book.author.isNotEmpty ? book.author : '双语藏书',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(
                      fontSize: 10.5,
                      color: Color(0xFF665E52),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildEinkWireframeCover() {
    final editionLabel =
        book.defaultEdition.isNotEmpty ? book.defaultEdition : '原文';

    return Container(
      decoration: BoxDecoration(
        color: Colors.white,
        border: Border.all(color: Colors.black, width: 1.5),
      ),
      padding: const EdgeInsets.all(4),
      child: Container(
        decoration: BoxDecoration(
          color: Colors.white,
          border: Border.all(color: Colors.black, width: 1),
        ),
        padding: const EdgeInsets.all(8),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: <Widget>[
                const Text(
                  'OPENBOOK',
                  style: TextStyle(
                    fontSize: 8.5,
                    fontWeight: FontWeight.w700,
                    letterSpacing: 0.8,
                    color: Colors.black,
                  ),
                ),
                Container(
                  padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 1),
                  decoration: BoxDecoration(
                    border: Border.all(color: Colors.black, width: 1),
                  ),
                  child: Text(
                    editionLabel,
                    style: const TextStyle(
                      fontSize: 9,
                      fontWeight: FontWeight.w700,
                      color: Colors.black,
                    ),
                  ),
                ),
              ],
            ),
            const Divider(color: Colors.black, thickness: 1, height: 12),
            Expanded(
              child: Text(
                book.title,
                maxLines: 3,
                overflow: TextOverflow.ellipsis,
                style: const TextStyle(
                  fontSize: 15,
                  height: 1.3,
                  fontWeight: FontWeight.w700,
                  color: Colors.black,
                ),
              ),
            ),
            const Divider(color: Colors.black, thickness: 1, height: 10),
            Text(
              book.author.isNotEmpty ? book.author : '双语藏书',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: const TextStyle(
                fontSize: 10.5,
                fontWeight: FontWeight.w600,
                color: Colors.black,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

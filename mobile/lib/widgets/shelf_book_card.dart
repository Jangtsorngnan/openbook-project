import 'package:flutter/material.dart';

import '../models/book_models.dart';
import '../theme/app_theme.dart';
import 'book_cover.dart';

/// One responsive layout and card for local and public catalog records.
class ShelfBookLayout extends StatelessWidget {
  const ShelfBookLayout({
    super.key,
    required this.count,
    required this.listMode,
    required this.itemBuilder,
  });
  final int count;
  final bool listMode;
  final IndexedWidgetBuilder itemBuilder;
  @override
  Widget build(BuildContext context) {
    const padding = EdgeInsets.fromLTRB(14, 14, 14, 24);
    if (listMode)
      return ListView.separated(
        padding: padding,
        cacheExtent: 0,
        itemCount: count,
        itemBuilder: itemBuilder,
        separatorBuilder: (_, __) => const SizedBox(height: 8),
      );
    return LayoutBuilder(
      builder: (context, constraints) {
        final width = constraints.maxWidth;
        return GridView.builder(
          padding: padding,
          cacheExtent: 0,
          gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
            crossAxisCount: width >= 900
                ? 4
                : width >= 620
                ? 3
                : 2,
            mainAxisSpacing: 12,
            crossAxisSpacing: 12,
            childAspectRatio: .62,
          ),
          itemCount: count,
          itemBuilder: itemBuilder,
        );
      },
    );
  }
}

class ShelfDisplayChoices extends StatelessWidget {
  const ShelfDisplayChoices({
    super.key,
    required this.listMode,
    required this.onChanged,
  });
  final bool listMode;
  final ValueChanged<bool> onChanged;
  @override
  Widget build(BuildContext context) => Wrap(
    spacing: 4,
    children: [
      ChoiceChip(
        key: const Key('shelf_cover_mode'),
        label: const Text('封面'),
        selected: !listMode,
        onSelected: (_) => onChanged(false),
        visualDensity: VisualDensity.compact,
      ),
      ChoiceChip(
        key: const Key('shelf_list_mode'),
        label: const Text('列表'),
        selected: listMode,
        onSelected: (_) => onChanged(true),
        visualDensity: VisualDensity.compact,
      ),
    ],
  );
}

class ShelfBookCard extends StatelessWidget {
  const ShelfBookCard({
    super.key,
    required this.book,
    required this.einkMode,
    required this.onOpen,
    this.onLongPress,
    this.listMode = false,
    this.cover,
    this.actionLabel,
    this.onAction,
    this.onUpdate,
    this.preferredLanguage,
  });
  final BookSummary book;
  final bool einkMode, listMode;
  final VoidCallback? onOpen, onLongPress, onAction, onUpdate;
  final Widget? cover;
  final String? actionLabel, preferredLanguage;

  @override
  Widget build(BuildContext context) {
    final palette = OpenBookPalette.resolve(context, einkMode: einkMode);
    final textStyle = TextStyle(fontSize: 11.5, color: palette.inkSecondary);
    final hiddenCount = book.translationLanguageLabels.length - 2;
    final languages = book.languageSummary(maxTranslations: 2, preferredLanguage: preferredLanguage);
    final meta = Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          book.title,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(
            fontSize: 14,
            fontWeight: FontWeight.w700,
            color: palette.ink,
          ),
        ),
        const SizedBox(height: 2),
        Row(
          children: [
            Expanded(
              child: Text(
                [
                  book.author.isNotEmpty ? book.author : '佚名',
                  ?book.catalogSource,
                ].join(' · '),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: textStyle,
              ),
            ),
            if (languages.isNotEmpty) ...[
              const SizedBox(width: 4),
              Flexible(
                flex: 3,
                child: Text(
                  languages,
                  key: Key('book_languages_${book.id}'),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: textStyle,
                ),
              ),
            ],
            if (hiddenCount > 0)
              InkWell(
                key: Key('book_more_languages_${book.id}'),
                onTap: () => showDialog<void>(
                  context: context,
                  builder: (context) => AlertDialog(
                    title: Text(book.title),
                    content: Text(book.languageSummary(preferredLanguage: preferredLanguage)),
                    actions: [
                      TextButton(
                        onPressed: () => Navigator.of(context).pop(),
                        child: const Text('关闭'),
                      ),
                    ],
                  ),
                ),
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 3,
                    vertical: 4,
                  ),
                  child: Text('+$hiddenCount', style: textStyle),
                ),
              ),
          ],
        ),
        if (actionLabel != null)
          Row(
            children: [
              Expanded(
                child: TextButton(
                  key: Key('catalog_action_${book.id}'),
                  onPressed: onAction,
                  style: TextButton.styleFrom(
                    padding: const EdgeInsets.symmetric(vertical: 3),
                    minimumSize: const Size(0, 30),
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  ),
                  child: Text(actionLabel!, overflow: TextOverflow.ellipsis),
                ),
              ),
              if (onUpdate != null)
                IconButton(
                  key: Key('catalog_update_${book.id}'),
                  onPressed: onUpdate,
                  tooltip: '更新此书',
                  icon: const Icon(Icons.refresh, size: 18),
                  visualDensity: VisualDensity.compact,
                ),
            ],
          ),
      ],
    );
    final bookCover = cover ?? BookCoverWidget(book: book, einkMode: einkMode);
    return GestureDetector(
      key: Key('book_card_${book.id}'),
      onTap: onOpen,
      onLongPress: onLongPress,
      child: Container(
        decoration: BoxDecoration(
          color: palette.surface,
          borderRadius: einkMode
              ? BorderRadius.zero
              : BorderRadius.circular(12),
          border: Border.all(color: palette.border, width: 1),
        ),
        padding: const EdgeInsets.all(9),
        child: listMode
            ? Row(
                children: [
                  // A small cover uses the same art but scales the original card
                  // canvas instead of squeezing its title and author into 60 px.
                  SizedBox(
                    width: 65,
                    height: 90,
                    child: FittedBox(
                      fit: BoxFit.contain,
                      child: SizedBox(
                        width: 128,
                        height: 176,
                        child: bookCover,
                      ),
                    ),
                  ),
                  const SizedBox(width: 12), Expanded(child: meta),
                ],
              )
            : Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Expanded(child: Center(child: bookCover)),
                  const SizedBox(height: 8),
                  meta,
                ],
              ),
      ),
    );
  }
}

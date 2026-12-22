import 'package:flutter/material.dart';

import '../models/book_models.dart';
import '../theme/app_theme.dart';

class BookMetadataEditResult {
  const BookMetadataEditResult({
    required this.author,
    required this.isbn,
    required this.tags,
  });

  final String author;
  final String isbn;
  final List<String> tags;
}

/// 编辑本地书籍的「作者 / ISBN / 10 类预设标签」，保存后直接写回本地 `数据/项目.json`。
class BookMetadataDialog extends StatefulWidget {
  const BookMetadataDialog({
    super.key,
    required this.book,
    required this.einkMode,
  });

  final BookSummary book;
  final bool einkMode;

  static Future<BookMetadataEditResult?> show(
    BuildContext context, {
    required BookSummary book,
    required bool einkMode,
  }) {
    return showDialog<BookMetadataEditResult>(
      context: context,
      barrierColor: einkMode ? Colors.black38 : Colors.black54,
      builder: (_) => BookMetadataDialog(book: book, einkMode: einkMode),
    );
  }

  @override
  State<BookMetadataDialog> createState() => _BookMetadataDialogState();
}

class _BookMetadataDialogState extends State<BookMetadataDialog> {
  late final TextEditingController _authorController;
  late final TextEditingController _isbnController;
  late final Set<String> _selectedTags;

  @override
  void initState() {
    super.initState();
    _authorController = TextEditingController(text: widget.book.author);
    _isbnController = TextEditingController(text: widget.book.isbn);
    _selectedTags = Set<String>.from(widget.book.tags);
  }

  @override
  void dispose() {
    _authorController.dispose();
    _isbnController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final palette = OpenBookPalette.resolve(context, einkMode: widget.einkMode);

    return AlertDialog(
      title: Text(
        '书目信息与标签 · ${widget.book.title}',
        style: TextStyle(
          fontSize: 16,
          fontWeight: FontWeight.w700,
          color: palette.ink,
        ),
      ),
      content: SizedBox(
        width: 380,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              TextField(
                key: const Key('meta_author_input'),
                controller: _authorController,
                decoration: const InputDecoration(
                  labelText: '作者',
                  hintText: '例如：鲁迅 / G. W. F. 黑格尔',
                ),
              ),
              const SizedBox(height: 12),
              TextField(
                key: const Key('meta_isbn_input'),
                controller: _isbnController,
                decoration: const InputDecoration(
                  labelText: 'ISBN（可选，支持 ISBN-10 / ISBN-13）',
                  hintText: '例如：978-7-100-12345-6',
                ),
              ),
              const SizedBox(height: 16),
              Text(
                '分类标签（10 类预设，可多选）',
                style: TextStyle(
                  fontSize: 13,
                  fontWeight: FontWeight.w600,
                  color: palette.ink,
                ),
              ),
              const SizedBox(height: 8),
              Wrap(
                spacing: 8,
                runSpacing: 8,
                children: kPresetTags.map((tag) {
                  final selected = _selectedTags.contains(tag);
                  return FilterChip(
                    label: Text(tag),
                    selected: selected,
                    onSelected: (value) {
                      setState(() {
                        if (value) {
                          _selectedTags.add(tag);
                        } else {
                          _selectedTags.remove(tag);
                        }
                      });
                    },
                  );
                }).toList(),
              ),
              const SizedBox(height: 8),
              Text(
                '保存后将直接写回本地 数据/项目.json。',
                style: TextStyle(
                  fontSize: 11.5,
                  color: palette.inkSecondary,
                ),
              ),
            ],
          ),
        ),
      ),
      actions: <Widget>[
        OutlinedButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('取消'),
        ),
        FilledButton(
          onPressed: () {
            final orderedTags = kPresetTags
                .where((tag) => _selectedTags.contains(tag))
                .toList();
            // Preserve any non-preset tags the book already had.
            for (final existing in _selectedTags) {
              if (!orderedTags.contains(existing)) {
                orderedTags.add(existing);
              }
            }
            Navigator.of(context).pop(
              BookMetadataEditResult(
                author: _authorController.text.trim(),
                isbn: _isbnController.text.trim(),
                tags: orderedTags,
              ),
            );
          },
          child: const Text('保存写回'),
        ),
      ],
    );
  }
}

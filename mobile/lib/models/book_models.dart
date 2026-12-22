import 'dart:collection';

/// 固定 10 类 OpenBook 预设分类标签。
const List<String> kPresetTags = <String>[
  '历史',
  '哲学',
  '文学',
  '人类学',
  '社会学',
  '数学',
  '密码学',
  '人工智能',
  '金融学',
  '经济学',
];

enum BlockKind {
  heading,
  paragraph,
  quote,
  list,
  table,
  caption,
  note,
  figure,
  gap,
  other,
}

BlockKind parseBlockKind(String? raw) {
  switch ((raw ?? '').trim().toLowerCase()) {
    case 'heading':
      return BlockKind.heading;
    case 'paragraph':
      return BlockKind.paragraph;
    case 'quote':
      return BlockKind.quote;
    case 'list':
      return BlockKind.list;
    case 'table':
      return BlockKind.table;
    case 'caption':
      return BlockKind.caption;
    case 'note':
      return BlockKind.note;
    case 'figure':
      return BlockKind.figure;
    case 'gap':
      return BlockKind.gap;
    default:
      return BlockKind.other;
  }
}

class BookProjectMeta {
  const BookProjectMeta({
    required this.title,
    this.author = '',
    this.isbn = '',
    this.edition = '',
    this.start = '',
    this.tags = const <String>[],
    this.extraFields = const <String, dynamic>{},
  });

  final String title;
  final String author;
  final String isbn;
  final String edition;
  final String start;
  final List<String> tags;
  final Map<String, dynamic> extraFields;

  BookProjectMeta copyWith({
    String? title,
    String? author,
    String? isbn,
    String? edition,
    String? start,
    List<String>? tags,
    Map<String, dynamic>? extraFields,
  }) {
    return BookProjectMeta(
      title: title ?? this.title,
      author: author ?? this.author,
      isbn: isbn ?? this.isbn,
      edition: edition ?? this.edition,
      start: start ?? this.start,
      tags: tags ?? this.tags,
      extraFields: extraFields ?? this.extraFields,
    );
  }

  Map<String, dynamic> toJson() {
    final map = LinkedHashMap<String, dynamic>.from(extraFields);
    map['title'] = title;
    map['author'] = author;
    map['isbn'] = isbn;
    if (edition.isNotEmpty) {
      map['edition'] = edition;
    }
    if (start.isNotEmpty) {
      map['start'] = start;
    }
    map['public_tags'] = tags;
    return map;
  }

  factory BookProjectMeta.fromJson(
    Map<String, dynamic> json, {
    required String fallbackTitle,
  }) {
    final knownKeys = <String>{
      'title',
      'author',
      'isbn',
      'edition',
      'start',
      'tags',
      'public_tags',
    };
    final extra = <String, dynamic>{};
    for (final entry in json.entries) {
      if (!knownKeys.contains(entry.key)) {
        extra[entry.key] = entry.value;
      }
    }

    final rawTitle = (json['title'] as String?)?.trim() ?? '';
    final rawTags = json['public_tags'] ?? json['tags'];
    final parsedTags = <String>[];
    if (rawTags is List) {
      for (final item in rawTags) {
        final t = item.toString().trim();
        if (t.isNotEmpty && !parsedTags.contains(t)) {
          parsedTags.add(t);
        }
      }
    }

    return BookProjectMeta(
      title: rawTitle.isNotEmpty ? rawTitle : fallbackTitle,
      author: (json['author']?.toString() ?? '').trim(),
      isbn: (json['isbn']?.toString() ?? '').trim(),
      edition: (json['edition']?.toString() ?? '').trim(),
      start: (json['start']?.toString() ?? '').trim(),
      tags: parsedTags,
      extraFields: extra,
    );
  }
}

class BookSummary {
  const BookSummary({
    required this.id,
    required this.dirPath,
    required this.title,
    required this.author,
    required this.isbn,
    required this.defaultEdition,
    required this.editions,
    required this.startChapter,
    required this.chapterIds,
    required this.tags,
    this.coverPath,
  });

  final String id;
  final String dirPath;
  final String title;
  final String author;
  final String isbn;
  final String defaultEdition;
  final List<String> editions;
  final String startChapter;
  final List<String> chapterIds;
  final List<String> tags;
  final String? coverPath;

  int get chapterCount => chapterIds.length;
  bool get hasTranslation => editions.isNotEmpty;

  BookSummary copyWith({
    String? title,
    String? author,
    String? isbn,
    String? defaultEdition,
    List<String>? editions,
    String? startChapter,
    List<String>? chapterIds,
    List<String>? tags,
    String? coverPath,
  }) {
    return BookSummary(
      id: id,
      dirPath: dirPath,
      title: title ?? this.title,
      author: author ?? this.author,
      isbn: isbn ?? this.isbn,
      defaultEdition: defaultEdition ?? this.defaultEdition,
      editions: editions ?? this.editions,
      startChapter: startChapter ?? this.startChapter,
      chapterIds: chapterIds ?? this.chapterIds,
      tags: tags ?? this.tags,
      coverPath: coverPath ?? this.coverPath,
    );
  }
}

class TextBlock {
  const TextBlock({
    required this.id,
    required this.kind,
    this.level = 1,
    this.sourceText = '',
    this.translatedText,
    this.asset,
    this.caption,
    this.listItems = const <String>[],
  });

  final String id;
  final BlockKind kind;
  final int level;
  final String sourceText;
  final String? translatedText;
  final String? asset;
  final String? caption;
  final List<String> listItems;

  bool get hasTranslation =>
      translatedText != null && translatedText!.trim().isNotEmpty;

  String get displayTranslation =>
      hasTranslation ? translatedText! : sourceText;

  String get searchableText {
    final parts = <String>[
      if (sourceText.isNotEmpty) sourceText,
      if (hasTranslation && translatedText != sourceText) translatedText!,
      if (caption != null && caption!.isNotEmpty) caption!,
    ];
    return parts.join('\n');
  }
}

class ChapterSummary {
  const ChapterSummary({
    required this.id,
    required this.title,
    required this.order,
  });

  final String id;
  final String title;
  final int order;
}

class ChapterData {
  const ChapterData({
    required this.id,
    required this.title,
    required this.order,
    required this.edition,
    required this.blocks,
    required this.bookDirPath,
  });

  final String id;
  final String title;
  final int order;
  final String edition;
  final List<TextBlock> blocks;
  final String bookDirPath;
}

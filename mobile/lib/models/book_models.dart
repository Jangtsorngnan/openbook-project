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

/// Normalize explicit metadata, never infer a language from a title or text.
String? normalizeBookLanguage(Object? raw) {
  if (raw is! String) return null;
  final code = raw.trim().toLowerCase().replaceAll('_', '-');
  const aliases = <String, String>{
    'english': 'en',
    '英语': 'en',
    '英文': 'en',
    'eng': 'en',
    'chinese': 'zh',
    '中文': 'zh',
    '汉语': 'zh',
    'chi': 'zh',
    'zho': 'zh',
    'japanese': 'ja',
    '日语': 'ja',
    '日文': 'ja',
    'jpn': 'ja',
    '简体中文': 'zh-hans',
    'zh-cn': 'zh-hans',
    '繁体中文': 'zh-hant',
    'zh-tw': 'zh-hant',
    'french': 'fr',
    '法语': 'fr',
    'fra': 'fr',
    'fre': 'fr',
    'german': 'de',
    '德语': 'de',
    'deu': 'de',
    'ger': 'de',
    'spanish': 'es',
    '西班牙语': 'es',
    'spa': 'es',
    'russian': 'ru',
    '俄语': 'ru',
    'rus': 'ru',
    'korean': 'ko',
    '韩语': 'ko',
    'kor': 'ko',
  };
  if (aliases.containsKey(code)) return aliases[code];
  if (const {'auto', 'unknown', 'und', 'mul', 'zxx', '未知'}.contains(code))
    return null;
  return code.length <= 35 &&
          RegExp(r'^[a-z]{2,3}(?:-[a-z0-9]{2,8})*$').hasMatch(code)
      ? code
      : null;
}

String bookLanguageLabel(String? code) {
  const labels = <String, String>{
    'zh': '中',
    'zh-hans': '简中',
    'zh-hant': '繁中',
    'en': '英',
    'ja': '日',
    'fr': '法',
    'de': '德',
    'ru': '俄',
    'ko': '韩',
    'es': '西',
    'it': '意',
    'pt': '葡',
    'ar': '阿',
    'la': '拉',
  };
  if (code == null || code.isEmpty) return '未标注';
  if (const {'zh-hans', 'zh-cn', 'zh-sg'}.contains(code)) return '简中';
  if (const {'zh-hant', 'zh-tw', 'zh-hk', 'zh-mo'}.contains(code)) return '繁中';
  final base = code.split('-').first;
  return labels[base] ?? base.toUpperCase();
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

  String? get sourceLanguage =>
      normalizeBookLanguage(extraFields['source_language']);

  String? languageForEdition(String id) {
    final explicit = extraFields['edition_languages'];
    if (explicit is Map && explicit.containsKey(id)) {
      return normalizeBookLanguage(explicit[id]);
    }
    return normalizeBookLanguage(extraFields['target_language']);
  }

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
    this.catalogSource,
    this.sourceLanguage,
    this.editionLanguages = const <String, String>{},
    this.readableEditions,
    this.bibliography = const <String, dynamic>{},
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
  final String? catalogSource;
  final String? sourceLanguage;
  final Map<String, String> editionLanguages;
  final Map<String, dynamic> bibliography;

  /// Existing empty editions stay selectable; only readable editions advertise languages.
  final List<String>? readableEditions;

  List<String> _knownLanguages(Iterable<String> versions) =>
      versions
          .map((ed) => editionLanguages[ed])
          .whereType<String>()
          .toSet()
          .toList()
        ..sort();

  List<String> get translationLanguages =>
      _knownLanguages(readableEditions ?? editions);

  Set<String> get readableLanguages => {
    if (sourceLanguage != null) sourceLanguage!,
    ...translationLanguages,
  };

  List<String> get languageGroups => [
    ..._knownLanguages(editions),
    if (editions.any((ed) => !editionLanguages.containsKey(ed))) '',
  ];

  List<String> editionsForLanguage(String language) =>
      editions.where((ed) => (editionLanguages[ed] ?? '') == language).toList();

  /// Shelf display only: explicit filter, then the Chinese UI fallback,
  /// then a readable default edition, then the remaining language codes.
  List<String> orderedTranslationLanguages({String? preferredLanguage}) {
    final remaining = translationLanguages.toList();
    final ordered = <String>[];
    bool prioritize(String? preference) {
      final language = normalizeBookLanguage(preference);
      if (language == null) return false;
      final exact = remaining.indexOf(language);
      final index = exact >= 0
          ? exact
          : remaining.indexWhere((code) =>
              code.split('-').first == language.split('-').first);
      if (index < 0) return false;
      ordered.add(remaining.removeAt(index));
      return true;
    }

    if (!prioritize(preferredLanguage)) prioritize('zh');
    final defaultLanguage = editionLanguages[defaultEdition];
    if ((readableEditions ?? editions).contains(defaultEdition) &&
        remaining.remove(defaultLanguage)) {
      ordered.add(defaultLanguage!);
    }
    return [...ordered, ...remaining];
  }

  List<String> get translationLanguageLabels =>
      orderedTranslationLanguages().map(bookLanguageLabel).toSet().toList();

  String languageSummary({int? maxTranslations, String? preferredLanguage}) {
    final labels = orderedTranslationLanguages(preferredLanguage: preferredLanguage)
        .map(bookLanguageLabel).toSet().toList();
    final source = sourceLanguage == null
        ? null
        : bookLanguageLabel(sourceLanguage);
    if (source != null && labels.length == 1 && labels.single == source) {
      return '原/译 $source';
    }
    final visible = maxTranslations == null
        ? labels
        : labels.take(maxTranslations);
    return [
      if (source != null) '原 $source',
      if (labels.isNotEmpty) '译 ${visible.join(' ')}',
    ].join(' · ');
  }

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
      catalogSource: catalogSource,
      sourceLanguage: sourceLanguage,
      editionLanguages: editionLanguages,
      readableEditions: readableEditions,
      bibliography: bibliography,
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

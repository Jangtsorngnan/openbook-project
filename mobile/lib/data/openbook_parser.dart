import 'edition_layout.dart';
import 'dart:convert';
import 'dart:io';

import 'package:path/path.dart' as p;

import '../models/book_models.dart';

/// 解析标准 OpenBook 0.1 交换格式书目目录：
/// `<书名>/数据/项目.json`、`数据/原文/C001.json`、`数据/译文/<语言>/<版次>/C001.json`、`数据/资源/`。
class OpenBookParser {
  const OpenBookParser();

  static const List<String> _coverExtensions = <String>[
    '.jpg',
    '.jpeg',
    '.png',
    '.webp',
    '.svg',
  ];

  static final RegExp _numericEditionPattern = RegExp(r'^[vV](\d+)$');

  /// 解析数字版次号，例如 `V3` -> `3`，非数字版次返回 `null`。
  static int? parseNumericEditionVersion(String editionName) {
    final match = _numericEditionPattern.firstMatch(editionName.trim());
    if (match == null) return null;
    return int.tryParse(match.group(1)!);
  }

  /// 计算指定版次的按段回退查找链。
  /// 数字版次如 `V3` 按 `V3 -> V2 -> V1` 逐级回退；命名版次独立读取。
  static List<String> resolveEditionFallbackChain(
    String selectedEdition,
    List<String> availableEditions, {
    Map<String, String> editionLanguages = const {},
    String? bookDirPath,
  }) {
    final clean = selectedEdition.trim();
    if (clean.isEmpty) return const <String>[];

    // Rust stores independent snapshots using a marker for the selected edition.
    // Its presence (not its contents) disables older fallback, including blank
    // paragraphs intentionally cleared in this snapshot.
    if (bookDirPath != null &&
        File(p.join(bookDirPath, '数据', '参考', '版本继承', '$clean.json'))
            .existsSync()) {
      return <String>[clean];
    }
    final targetVersion = parseNumericEditionVersion(clean);
    if (targetVersion == null) {
      return availableEditions.contains(clean)
          ? <String>[clean]
          : <String>[clean];
    }

    final numericEditions = <MapEntry<int, String>>[];
    for (final ed in availableEditions) {
      final ver = parseNumericEditionVersion(ed);
      if (editionLanguages[ed] != editionLanguages[clean]) continue;
      if (ver != null && ver <= targetVersion) {
        numericEditions.add(MapEntry<int, String>(ver, ed));
      }
    }
    numericEditions.sort((a, b) => b.key.compareTo(a.key));
    if (numericEditions.isEmpty) {
      return <String>[clean];
    }
    return numericEditions.map((e) => e.value).toList();
  }

  /// 检查目录是否为有效的 OpenBook 书籍目录（包含 `数据/原文/*.json`）。
  bool isValidBookDir(Directory dir) {
    final sourceDir = Directory(p.join(dir.path, '数据', '原文'));
    if (!sourceDir.existsSync()) return false;
    try {
      for (final entity in sourceDir.listSync(followLinks: false)) {
        if (entity is File && _isChapterJsonFile(entity.path)) {
          return true;
        }
      }
    } catch (_) {
      return false;
    }
    return false;
  }

  bool _isChapterJsonFile(String filePath) {
    final name = p.basename(filePath);
    if (name.startsWith('.') || name.startsWith('_')) return false;
    return name.toLowerCase().endsWith('.json');
  }

  String _stripBom(String raw) {
    if (raw.startsWith('\uFEFF')) {
      return raw.substring(1);
    }
    return raw;
  }

  dynamic _decodeJsonFile(File file) {
    final raw = _stripBom(file.readAsStringSync(encoding: utf8));
    return jsonDecode(raw);
  }

  BookProjectMeta readProjectMeta(Directory bookDir) {
    final fallbackTitle = p.basename(bookDir.path);
    final projectFile = File(p.join(bookDir.path, '数据', '项目.json'));
    if (!projectFile.existsSync()) {
      return BookProjectMeta(title: fallbackTitle);
    }
    try {
      final decoded = _decodeJsonFile(projectFile);
      if (decoded is Map<String, dynamic>) {
        final stored = decoded['edition_languages'];
        final languages = <String, dynamic>{
          if (stored is Map<String, dynamic>) ...stored,
        };
        for (final entry in editionFolders(projectFile.parent).entries) {
          final parent = entry.value.parent;
          if (parent.path != projectFile.parent.path) {
            languages[entry.key] = p.basename(parent.path);
          }
        }
        decoded['edition_languages'] = languages;
        return BookProjectMeta.fromJson(decoded, fallbackTitle: fallbackTitle);
      }
      if (decoded is Map) {
        return BookProjectMeta.fromJson(
          decoded.map((k, v) => MapEntry(k.toString(), v)),
          fallbackTitle: fallbackTitle,
        );
      }
    } catch (_) {
      // Fallback to directory name if 项目.json is malformed.
    }
    return BookProjectMeta(title: fallbackTitle);
  }

  List<String> listEditions(Directory bookDir) {
    final dataDir = Directory(p.join(bookDir.path, '数据'));
    if (!dataDir.existsSync()) return const <String>[];

    final numeric = <MapEntry<int, String>>[];
    final named = <String>[];

    for (final entity in editionFolders(dataDir).values) {
      final name = p.basename(entity.path);

      final hasJson = entity
          .listSync(followLinks: false)
          .any((e) => e is File && _isChapterJsonFile(e.path));
      if (!hasJson) continue;

      final ver = parseNumericEditionVersion(name);
      if (ver != null) {
        numeric.add(MapEntry<int, String>(ver, name));
      } else {
        named.add(name);
      }
    }

    numeric.sort((a, b) => a.key.compareTo(b.key));
    named.sort();
    return <String>[...numeric.map((e) => e.value), ...named];
  }

  String resolveDefaultEdition(BookProjectMeta meta, List<String> editions) {
    if (meta.edition.isNotEmpty && editions.contains(meta.edition)) {
      return meta.edition;
    }
    // Prefer highest numeric edition when none explicitly configured.
    final numeric = <MapEntry<int, String>>[];
    for (final ed in editions) {
      final ver = parseNumericEditionVersion(ed);
      if (ver != null) {
        numeric.add(MapEntry<int, String>(ver, ed));
      }
    }
    if (numeric.isNotEmpty) {
      numeric.sort((a, b) => b.key.compareTo(a.key));
      return numeric.first.value;
    }
    return editions.isNotEmpty ? editions.first : '';
  }

  List<String> listChapterIds(Directory bookDir) {
    final sourceDir = Directory(p.join(bookDir.path, '数据', '原文'));
    if (!sourceDir.existsSync()) return const <String>[];

    final entries = <_ChapterOrderEntry>[];
    for (final entity in sourceDir.listSync(followLinks: false)) {
      if (entity is! File || !_isChapterJsonFile(entity.path)) continue;
      final id = p.basenameWithoutExtension(entity.path);
      int? order;
      try {
        final decoded = _decodeJsonFile(entity);
        if (decoded is Map && decoded['order'] is num) {
          order = (decoded['order'] as num).toInt();
        }
      } catch (_) {
        // Use natural filename order if quick peek fails.
      }
      entries.add(_ChapterOrderEntry(id: id, order: order));
    }

    entries.sort((a, b) {
      if (a.order != null && b.order != null && a.order != b.order) {
        return a.order!.compareTo(b.order!);
      }
      return _naturalCompare(a.id, b.id);
    });
    return entries.map((e) => e.id).toList();
  }

  String? findCoverPath(Directory bookDir) {
    final assetsDir = Directory(p.join(bookDir.path, '数据', '资源'));
    if (!assetsDir.existsSync()) return null;

    final files = assetsDir
        .listSync(followLinks: false)
        .whereType<File>()
        .toList();
    for (final stem in const <String>['封面', 'cover']) {
      for (final ext in _coverExtensions) {
        final target = '$stem$ext'.toLowerCase();
        for (final file in files) {
          if (p.basename(file.path).toLowerCase() == target) {
            return file.path;
          }
        }
      }
    }
    return null;
  }

  BookSummary? parseBookSummary(Directory bookDir, {String? catalogSource}) {
    if (!isValidBookDir(bookDir)) return null;

    final id = p.basename(bookDir.path);
    final meta = readProjectMeta(bookDir);
    final candidates = listEditions(bookDir);
    final chapterIds = listChapterIds(bookDir);
    if (chapterIds.isEmpty) return null;

    final candidateLanguages = <String, String>{
      for (final edition in candidates)
        if (meta.languageForEdition(edition) case final String language)
          edition: language,
    };
    final readableEditions = _readableEditions(
      bookDir,
      chapterIds,
      candidates,
      candidateLanguages,
    );
    final defaultEdition = resolveDefaultEdition(meta, candidates);

    final startChapter =
        meta.start.isNotEmpty && chapterIds.contains(meta.start)
        ? meta.start
        : chapterIds.first;

    return BookSummary(
      id: id,
      dirPath: bookDir.path,
      title: meta.title,
      author: meta.author,
      isbn: meta.isbn,
      defaultEdition: defaultEdition,
      editions: candidates,
      startChapter: startChapter,
      chapterIds: chapterIds,
      tags: meta.tags,
      coverPath: findCoverPath(bookDir),
      catalogSource: catalogSource,
      sourceLanguage: meta.sourceLanguage,
      editionLanguages: candidateLanguages,
      readableEditions: readableEditions,
      bibliography: {
        for (final key in [
          'description', 'source_edition', 'edition_metadata', 'reference_editions'
        ])
          if (meta.extraFields.containsKey(key)) key: meta.extraFields[key],
      },
    );
  }

  // A directory or metadata declaration alone is not a readable translation.
  // Scan until the first matching nonblank source block per candidate. Numeric
  // editions can also inherit actual blocks from older same-language versions.
  List<String> _readableEditions(
    Directory bookDir,
    List<String> chapterIds,
    List<String> candidates,
    Map<String, String> languages,
  ) {
    final sourceIds = <String, Set<String>>{};
    Set<String> idsFor(String chapterId) =>
        sourceIds.putIfAbsent(chapterId, () {
          try {
            final decoded = _decodeJsonFile(
              File(p.join(bookDir.path, '数据', '原文', '$chapterId.json')),
            );
            final blocks = decoded is List
                ? decoded
                : decoded is Map
                ? decoded['blocks']
                : null;
            if (blocks is! List) return <String>{};
            final ids = <String>{};
            for (var i = 0; i < blocks.length; i++) {
              final block = blocks[i];
              if (block is! Map) continue;
              final kind = parseBlockKind(block['kind']?.toString());
              if (kind == BlockKind.figure || kind == BlockKind.gap) continue;
              final rawId = (block['id']?.toString() ?? '').trim();
              ids.add(
                rawId.isNotEmpty
                    ? rawId
                    : '$chapterId-B${(i + 1).toString().padLeft(4, '0')}',
              );
            }
            return ids;
          } catch (_) {
            return <String>{};
          }
        });
    final direct = <String>{};
    for (final edition in candidates) {
      for (final chapterId in chapterIds) {
        final translations = _loadMergedTranslations(bookDir.path, chapterId, [
          edition,
        ]);
        if (translations.isNotEmpty &&
            translations.keys.any(idsFor(chapterId).contains)) {
          direct.add(edition);
          break;
        }
      }
    }
    return candidates
        .where(
          (edition) => resolveEditionFallbackChain(
            edition,
            candidates,
            editionLanguages: languages,
            bookDirPath: bookDir.path,
          ).any(direct.contains),
        )
        .toList();
  }

  List<ChapterSummary> listChapterSummaries(
    BookSummary book, {
    String? edition,
  }) {
    final resolvedEdition = (edition != null && edition.isNotEmpty)
        ? edition
        : book.defaultEdition;
    final summaries = <ChapterSummary>[];
    for (var i = 0; i < book.chapterIds.length; i++) {
      final chapterId = book.chapterIds[i];
      final chapter = loadChapter(book, chapterId, edition: resolvedEdition);
      summaries.add(
        ChapterSummary(
          id: chapterId,
          title: chapter.title,
          order: chapter.order >= 0 ? chapter.order : i + 1,
        ),
      );
    }
    return summaries;
  }

  ChapterData loadChapter(
    BookSummary book,
    String chapterId, {
    String? edition,
  }) {
    final sourceFile = File(
      p.join(book.dirPath, '数据', '原文', '$chapterId.json'),
    );
    if (!sourceFile.existsSync()) {
      return ChapterData(
        id: chapterId,
        title: chapterId,
        order: -1,
        edition: edition ?? book.defaultEdition,
        blocks: const <TextBlock>[],
        bookDirPath: book.dirPath,
      );
    }

    final decoded = _decodeJsonFile(sourceFile);
    String explicitTitle = '';
    int order = -1;
    List<dynamic> rawBlocks = const <dynamic>[];

    if (decoded is List) {
      rawBlocks = decoded;
    } else if (decoded is Map) {
      explicitTitle = (decoded['title']?.toString() ?? '').trim();
      if (decoded['order'] is num) {
        order = (decoded['order'] as num).toInt();
      }
      final blocksField = decoded['blocks'];
      if (blocksField is List) {
        rawBlocks = blocksField;
      }
    }

    final targetEdition = (edition != null && edition.isNotEmpty)
        ? edition
        : book.defaultEdition;
    final chain = resolveEditionFallbackChain(
      targetEdition,
      book.editions,
      editionLanguages: book.editionLanguages,
      bookDirPath: book.dirPath,
    );
    final mergedTranslations = _loadMergedTranslations(
      book.dirPath,
      chapterId,
      chain,
    );

    final blocks = <TextBlock>[];
    String? firstHeadingTranslated;
    String? firstHeadingSource;

    for (var i = 0; i < rawBlocks.length; i++) {
      final rawItem = rawBlocks[i];
      if (rawItem is! Map) continue;
      final map = rawItem.map((k, v) => MapEntry(k.toString(), v));
      final blockId = (map['id']?.toString() ?? '').trim().isNotEmpty
          ? map['id'].toString().trim()
          : '$chapterId-B${(i + 1).toString().padLeft(4, '0')}';
      final kind = parseBlockKind(map['kind']?.toString());
      final level = (map['level'] as num?)?.toInt() ?? 1;
      final listItems = _extractListItems(map);
      final sourceText = _extractSourceText(map, kind, listItems);
      final asset = (map['asset']?.toString() ?? '').trim();
      final caption = (map['caption']?.toString() ?? '').trim();
      final translated = mergedTranslations[blockId];

      if (kind == BlockKind.heading && firstHeadingSource == null) {
        if (sourceText.isNotEmpty) firstHeadingSource = sourceText;
        if (translated != null && translated.trim().isNotEmpty) {
          firstHeadingTranslated = translated.trim();
        }
      }

      blocks.add(
        TextBlock(
          id: blockId,
          kind: kind,
          level: level,
          sourceText: sourceText,
          translatedText: translated,
          asset: asset.isEmpty ? null : asset,
          caption: caption.isEmpty ? null : caption,
          listItems: listItems,
        ),
      );
    }

    final chapterTitle =
        firstHeadingTranslated ??
        (explicitTitle.isNotEmpty ? explicitTitle : null) ??
        firstHeadingSource ??
        chapterId;

    return ChapterData(
      id: chapterId,
      title: chapterTitle,
      order: order,
      edition: targetEdition,
      blocks: blocks,
      bookDirPath: book.dirPath,
    );
  }

  /// 按回退链合并译本映射：低版次先写入，高版次覆盖非空译文。
  Map<String, String> _loadMergedTranslations(
    String bookDirPath,
    String chapterId,
    List<String> descendingChain,
  ) {
    final merged = <String, String>{};
    for (final edition in descendingChain.reversed) {
      final file = editionFile(bookDirPath, edition, chapterId);
      if (!file.existsSync()) continue;
      try {
        final decoded = _decodeJsonFile(file);
        if (decoded is Map) {
          for (final entry in decoded.entries) {
            final key = entry.key.toString();
            final value = entry.value;
            String? textValue;
            if (value is String) {
              textValue = value;
            } else if (value is Map && value['text'] is String) {
              textValue = value['text'] as String;
            }
            if (textValue != null && textValue.trim().isNotEmpty) {
              merged[key] = textValue;
            }
          }
        }
      } catch (_) {
        // Ignore corrupted translation file for one edition and continue fallback.
      }
    }
    return merged;
  }

  List<String> _extractListItems(Map<String, dynamic> map) {
    final items = map['items'];
    if (items is! List) return const <String>[];
    return items
        .map((item) {
          if (item is String) return item.trim();
          if (item is Map && item['text'] != null) {
            return item['text'].toString().trim();
          }
          return item.toString().trim();
        })
        .where((s) => s.isNotEmpty)
        .toList();
  }

  String _extractSourceText(
    Map<String, dynamic> map,
    BlockKind kind,
    List<String> listItems,
  ) {
    final directText = (map['text']?.toString() ?? '').trim();
    if (directText.isNotEmpty) return directText;

    if (kind == BlockKind.list && listItems.isNotEmpty) {
      return listItems.map((e) => '• $e').join('\n');
    }

    if (kind == BlockKind.table) {
      final rows = map['rows'];
      if (rows is List) {
        final lines = <String>[];
        for (final row in rows) {
          if (row is List) {
            lines.add(row.map((cell) => cell.toString().trim()).join(' | '));
          } else {
            lines.add(row.toString().trim());
          }
        }
        return lines.where((l) => l.isNotEmpty).join('\n');
      }
    }

    if (kind == BlockKind.figure) {
      return (map['caption']?.toString() ?? '').trim();
    }

    return '';
  }

  /// 将块内相对资产路径（如 `数据/资源/plate.png`）安全解析为书目录内的绝对路径。
  File? resolveAssetFile(String bookDirPath, String? relativeAsset) {
    if (relativeAsset == null || relativeAsset.trim().isEmpty) return null;
    final normalizedRoot = p.canonicalize(bookDirPath);
    final cleaned = relativeAsset.replaceAll('\\', '/').trim();
    final candidate = p.canonicalize(p.join(normalizedRoot, cleaned));
    if (!p.isWithin(normalizedRoot, candidate)) return null;
    final file = File(candidate);
    return file.existsSync() ? file : null;
  }

  static int _naturalCompare(String a, String b) {
    final reg = RegExp(r'(\d+|\D+)');
    final partsA = reg.allMatches(a).map((m) => m.group(0)!).toList();
    final partsB = reg.allMatches(b).map((m) => m.group(0)!).toList();
    final len = partsA.length < partsB.length ? partsA.length : partsB.length;
    for (var i = 0; i < len; i++) {
      final pa = partsA[i];
      final pb = partsB[i];
      final na = int.tryParse(pa);
      final nb = int.tryParse(pb);
      if (na != null && nb != null) {
        if (na != nb) return na.compareTo(nb);
      } else {
        final cmp = pa.compareTo(pb);
        if (cmp != 0) return cmp;
      }
    }
    return partsA.length.compareTo(partsB.length);
  }
}

class _ChapterOrderEntry {
  const _ChapterOrderEntry({required this.id, required this.order});

  final String id;
  final int? order;
}

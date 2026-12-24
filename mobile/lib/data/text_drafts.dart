import 'dart:convert';
import 'dart:io';

import 'package:crypto/crypto.dart';
import 'package:path/path.dart' as p;

import '../models/book_models.dart';
import 'openbook_parser.dart';

/// Text-only personal sidecars. Never write to book directories or receipts.
class TextDraft {
  const TextDraft({
    required this.chapter,
    required this.id,
    required this.previous,
    required this.text,
    required this.source,
  });

  final String chapter, id, previous, text, source;

  Map<String, String> toJson() => {
    'chapter': chapter,
    'id': id,
    'previous': previous,
    'text': text,
    'source': source,
  };

  Map<String, String> revision() => {...toJson()}..remove('source');

  factory TextDraft.fromJson(Map data) => TextDraft(
    chapter: data['chapter'] as String,
    id: data['id'] as String,
    previous: data['previous'] as String,
    text: data['text'] as String,
    source: data['source'] as String,
  );
}

class TextDraftStore {
  TextDraftStore(Directory stateDir, this.book, this.edition)
    : directory = Directory(
        p.join(
          stateDir.path,
          'text-drafts',
          _digest([
            p.basename(p.dirname(book.dirPath)) == 'catalog-copies'
                ? 'catalog'
                : 'private',
            book.id,
            edition,
          ]),
        ),
      );

  final BookSummary book;
  final String edition;
  final Directory directory;

  static String _digest(List<String> identity) =>
      sha256.convert(utf8.encode(jsonEncode(identity))).toString();

  bool get usable =>
      book.editions.contains(edition) &&
      edition.isNotEmpty &&
      edition.length <= 120 &&
      RegExp(r'^[\w-]+$').hasMatch(edition);

  File _file(String chapter, String block) =>
      File(p.join(directory.path, '${_digest([chapter, block])}.json'));

  /// Use exact target edition, never an inherited/display-only translation.
  Map<String, dynamic> _translations(String chapter) {
    if (!usable ||
        !book.chapterIds.contains(chapter) ||
        !RegExp(r'^[\w-]+$').hasMatch(chapter)) {
      return {};
    }
    final file = File(p.join(book.dirPath, '数据', edition, '$chapter.json'));
    if (!file.existsSync()) return {};
    final data = jsonDecode(file.readAsStringSync());
    if (data is! Map) throw const FormatException('译文格式无效');
    return data.cast<String, dynamic>();
  }

  String? baseText(String chapter, String id) {
    final value = _translations(chapter)[id];
    // Web revisions/2 compares the exact stored string, not an object or
    // inherited edition. Non-standard rows remain read-only.
    return value is String && value.trim().isNotEmpty ? value : null;
  }

  bool eligible(String chapter, TextBlock block) =>
      usable &&
      block.kind != BlockKind.figure &&
      block.kind != BlockKind.gap &&
      block.id.isNotEmpty &&
      block.id.length <= 256 &&
      baseText(chapter, block.id) != null;

  List<TextDraft> list() {
    if (!directory.existsSync()) return [];
    final drafts = <TextDraft>[];
    for (final entity in directory.listSync(followLinks: false)) {
      if (entity is! File || !p.basename(entity.path).endsWith('.json')) {
        continue;
      }
      final data = jsonDecode(entity.readAsStringSync());
      if (data is! Map) throw const FormatException('个人改稿格式无效');
      final draft = TextDraft.fromJson(data);
      if (_file(draft.chapter, draft.id).path != entity.path ||
          draft.previous.length > 100000 ||
          draft.text.length > 100000) {
        throw const FormatException('个人改稿标识无效');
      }
      drafts.add(draft);
    }
    drafts.sort((a, b) {
      final chapter = a.chapter.compareTo(b.chapter);
      return chapter == 0 ? a.id.compareTo(b.id) : chapter;
    });
    return drafts;
  }

  bool conflict(TextDraft draft, TextBlock? block) =>
      block == null ||
      block.kind == BlockKind.figure ||
      block.kind == BlockKind.gap ||
      block.sourceText != draft.source ||
      baseText(draft.chapter, draft.id) != draft.previous;

  void save(
    String chapter,
    TextBlock block,
    String text, {
    TextDraft? existing,
  }) {
    final previous = baseText(chapter, block.id);
    final current = const OpenBookParser()
        .loadChapter(book, chapter, edition: edition)
        .blocks
        .where((item) => item.id == block.id)
        .firstOrNull;
    if (!eligible(chapter, block) ||
        previous == null ||
        previous != block.translatedText ||
        current?.sourceText != block.sourceText ||
        current?.translatedText != previous ||
        (existing != null && conflict(existing, block))) {
      throw StateError('底本已变化或本段并非本版译文，请勿覆盖');
    }
    if (text.trim().isEmpty ||
        text.length > 100000 ||
        previous.length > 100000) {
      throw const FormatException('译文不能为空或超过十万字符');
    }
    // Prevent overwriting another reader's newer personal edit.
    final actual = list()
        .where((d) => d.chapter == chapter && d.id == block.id)
        .firstOrNull;
    if (actual?.text != existing?.text ||
        actual?.previous != existing?.previous) {
      throw StateError('个人改稿已更新，请重新打开');
    }
    if (text == previous) {
      restore(chapter, block.id, expected: existing);
      return;
    }
    directory.createSync(recursive: true);
    final file = _file(chapter, block.id);
    final temp = File(
      '${file.path}.${DateTime.now().microsecondsSinceEpoch}.tmp',
    );
    try {
      temp.writeAsStringSync(
        jsonEncode(
          TextDraft(
            chapter: chapter,
            id: block.id,
            previous: previous,
            text: text,
            source: block.sourceText,
          ).toJson(),
        ),
        flush: true,
      );
      temp.renameSync(file.path);
    } finally {
      if (temp.existsSync()) temp.deleteSync();
    }
  }

  void restore(String chapter, String block, {required TextDraft? expected}) {
    final current = list()
        .where((d) => d.chapter == chapter && d.id == block)
        .firstOrNull;
    if (current?.text != expected?.text ||
        current?.previous != expected?.previous) {
      throw StateError('个人改稿已更新，请重新打开');
    }
    final file = _file(chapter, block);
    if (file.existsSync()) file.deleteSync();
  }

  ChapterData overlay(ChapterData base, List<TextDraft> drafts) {
    final pending = {
      for (final d in drafts.where((d) => d.chapter == base.id)) d.id: d,
    };
    return ChapterData(
      id: base.id,
      title: base.title,
      order: base.order,
      edition: base.edition,
      bookDirPath: base.bookDirPath,
      blocks: base.blocks.map((block) {
        final d = pending[block.id];
        if (d == null || conflict(d, block)) return block;
        return TextBlock(
          id: block.id,
          kind: block.kind,
          level: block.level,
          sourceText: block.sourceText,
          translatedText: d.text,
          asset: block.asset,
          caption: block.caption,
          listItems: block.listItems,
        );
      }).toList(),
    );
  }

  /// Station import IDs differ from local/downloaded reader IDs; never infer
  /// them. The user must check actual station book ID & edition. The receiving
  /// Rust reviewer still rechecks every previous value; no upload occurs.
  String exportBundle({required String stationId, required bool confirmed}) {
    if (!confirmed || !RegExp(r'^[a-z0-9-]{1,64}$').hasMatch(stationId)) {
      throw const FormatException('请核对目标站内书号及译本');
    }
    final drafts = list();
    if (drafts.isEmpty) throw StateError('没有个人改稿');
    if (drafts.length > 10000) throw StateError('改稿条目过多');
    final chapters = <String, ChapterData>{};
    for (final draft in drafts) {
      final chapter = chapters.putIfAbsent(
        draft.chapter,
        () => const OpenBookParser().loadChapter(
          book,
          draft.chapter,
          edition: edition,
        ),
      );
      final block = chapter.blocks.where((b) => b.id == draft.id).firstOrNull;
      if (conflict(draft, block)) {
        throw StateError('改稿底本已变化：${draft.chapter}/${draft.id}，请先处理冲突');
      }
    }
    final result = const JsonEncoder.withIndent('  ').convert({
      'format': 'open-book-library/revisions/2',
      'book': {'id': stationId, 'title': book.title, 'edition': edition},
      'target': edition,
      'changes': drafts.map((d) => d.revision()).toList(),
      'images': [],
    });
    if (utf8.encode(result).length > 16 * 1024 * 1024) {
      throw StateError('改稿包超过 16 MiB');
    }
    return result;
  }
}

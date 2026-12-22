import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:openbook_mobile/data/local_storage.dart';
import 'package:openbook_mobile/data/openbook_parser.dart';
import 'package:openbook_mobile/models/book_models.dart';
import 'package:openbook_mobile/models/reader_models.dart';
import 'package:path/path.dart' as p;

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late Directory tempRoot;
  late LocalStorage storage;
  const parser = OpenBookParser();

  setUp(() async {
    tempRoot = await Directory.systemTemp.createTemp('openbook_parser_test_');
    storage = LocalStorage(rootDir: tempRoot, parser: parser);
    await storage.ensureDirectories();
  });

  tearDown(() async {
    if (tempRoot.existsSync()) {
      await tempRoot.delete(recursive: true);
    }
  });

  test('seeds built-in 《山谷来信》 demo book with 文学 tag on first launch', () async {
    final firstSeed = await storage.seedDemoBookIfNeeded();
    expect(firstSeed, isTrue);

    final secondSeed = await storage.seedDemoBookIfNeeded();
    expect(secondSeed, isFalse);

    final books = await storage.listBooks();
    expect(books.length, 1);

    final demo = books.first;
    expect(demo.title, '山谷来信');
    expect(demo.author, '开放书库');
    expect(demo.tags, contains('文学'));
    expect(demo.editions, contains('V1'));
    expect(demo.chapterIds, <String>['C001']);

    final chapter = parser.loadChapter(demo, 'C001');
    expect(chapter.title, '山谷来信');
    expect(chapter.blocks.length, 4);
    expect(chapter.blocks.first.kind, BlockKind.heading);
    expect(chapter.blocks[1].translatedText, contains('我们到旅店时天早已黑了'));
    expect(chapter.blocks[3].sourceText, contains('playing the piano'));
  });

  test('resolves numeric edition fallback V3 -> V2 -> V1 and standalone named edition', () async {
    final bookDir = Directory(p.join(storage.booksDir.path, '版次测试书'));
    final dataDir = Directory(p.join(bookDir.path, '数据'));
    for (final sub in const <String>['原文', 'V1', 'V2', 'V3', '初校', '资源']) {
      await Directory(p.join(dataDir.path, sub)).create(recursive: true);
    }

    await File(p.join(dataDir.path, '项目.json')).writeAsString(
      jsonEncode(<String, dynamic>{
        'schema': 2,
        'title': '版次测试书',
        'author': '测试作者',
        'isbn': '978-7-100-00001-0',
        'edition': 'V3',
        'start': 'C001',
        'tags': <String>['历史', '哲学'],
        'skip': <String>['C099'],
      }),
    );

    // Object form with explicit title, order, and varied block kinds.
    await File(p.join(dataDir.path, '原文', 'C001.json')).writeAsString(
      jsonEncode(<String, dynamic>{
        'order': 1,
        'title': 'Chapter One',
        'blocks': <Map<String, dynamic>>[
          {'id': 'C001-B0001', 'kind': 'heading', 'level': 1, 'text': 'Title EN'},
          {'id': 'C001-B0002', 'kind': 'paragraph', 'text': 'Para 2 EN'},
          {'id': 'C001-B0003', 'kind': 'quote', 'text': 'Quote 3 EN'},
          {'id': 'C001-B0004', 'kind': 'paragraph', 'text': 'Untranslated EN'},
          {'id': 'C001-B0005', 'kind': 'list', 'items': ['Item A', 'Item B']},
          {'id': 'C001-B0006', 'kind': 'table', 'rows': [['Col1', 'Col2'], ['Val1', 'Val2']]},
          {'id': 'C001-B0007', 'kind': 'figure', 'asset': '数据/资源/fig.png', 'caption': 'Fig 1'},
          {'id': 'C001-B0008', 'kind': 'gap'},
        ],
      }),
    );

    await File(p.join(dataDir.path, 'V1', 'C001.json')).writeAsString(
      jsonEncode(<String, String>{
        'C001-B0001': '标题 V1',
        'C001-B0002': '二段 V1',
        'C001-B0003': '引文 V1',
      }),
    );
    await File(p.join(dataDir.path, 'V2', 'C001.json')).writeAsString(
      jsonEncode(<String, String>{
        'C001-B0002': '二段 V2',
      }),
    );
    await File(p.join(dataDir.path, 'V3', 'C001.json')).writeAsString(
      jsonEncode(<String, String>{
        'C001-B0001': '标题 V3',
      }),
    );
    await File(p.join(dataDir.path, '初校', 'C001.json')).writeAsString(
      jsonEncode(<String, String>{
        'C001-B0001': '标题 初校',
      }),
    );
    await File(p.join(dataDir.path, '资源', '封面.svg'))
        .writeAsString('<svg xmlns="http://www.w3.org/2000/svg"></svg>');
    await File(p.join(dataDir.path, '资源', 'fig.png')).writeAsBytes(<int>[1, 2, 3]);

    final summary = parser.parseBookSummary(bookDir);
    expect(summary, isNotNull);
    expect(summary!.defaultEdition, 'V3');
    expect(summary.editions, <String>['V1', 'V2', 'V3', '初校']);
    expect(summary.coverPath, endsWith('封面.svg'));

    // V3 inherits B2 from V2, B3 from V1, and falls back to source for B4.
    final v3 = parser.loadChapter(summary, 'C001', edition: 'V3');
    expect(v3.blocks[0].translatedText, '标题 V3');
    expect(v3.blocks[1].translatedText, '二段 V2');
    expect(v3.blocks[2].translatedText, '引文 V1');
    expect(v3.blocks[3].hasTranslation, isFalse);
    expect(v3.blocks[3].displayTranslation, 'Untranslated EN');
    expect(v3.blocks[4].kind, BlockKind.list);
    expect(v3.blocks[4].sourceText, contains('Item A'));
    expect(v3.blocks[5].kind, BlockKind.table);
    expect(v3.blocks[5].sourceText, contains('Col1 | Col2'));
    expect(v3.blocks[6].kind, BlockKind.figure);
    expect(parser.resolveAssetFile(summary.dirPath, v3.blocks[6].asset), isNotNull);
    expect(parser.resolveAssetFile(summary.dirPath, '../../etc/passwd'), isNull);
    expect(v3.blocks[7].kind, BlockKind.gap);

    // Named edition reads standalone without inheriting V1/V2/V3.
    final named = parser.loadChapter(summary, 'C001', edition: '初校');
    expect(named.blocks[0].translatedText, '标题 初校');
    expect(named.blocks[1].hasTranslation, isFalse);

    // Updating metadata preserves unknown fields such as schema & skip.
    final updated = await storage.updateBookMetadata(
      bookDirPath: bookDir.path,
      author: '修订作者',
      isbn: '978-7-200-54321-0',
      tags: <String>['哲学', '社会学'],
    );
    expect(updated.author, '修订作者');
    expect(updated.isbn, '978-7-200-54321-0');
    expect(updated.tags, <String>['哲学', '社会学']);

    final rawJson = jsonDecode(
      await File(p.join(dataDir.path, '项目.json')).readAsString(),
    ) as Map<String, dynamic>;
    expect(rawJson['schema'], 2);
    expect(rawJson['skip'], <dynamic>['C099']);
  });

  test('persists app settings and reading progress reliably', () async {
    const settings = AppSettings(
      fontSize: 21.0,
      lineHeight: 1.8,
      readingMode: ReadingMode.translation,
      einkMode: true,
      einkPaginated: true,
      volumeKeysEnabled: true,
      einkFullRefreshEvery: 5,
      semanticServerUrl: 'http://192.168.1.50:8787',
    );
    await storage.saveSettings(settings);
    final loadedSettings = await storage.loadSettings();
    expect(loadedSettings.fontSize, 21.0);
    expect(loadedSettings.einkMode, isTrue);
    expect(loadedSettings.volumeKeysEnabled, isTrue);
    expect(loadedSettings.einkFullRefreshEvery, 5);
    expect(loadedSettings.semanticServerUrl, 'http://192.168.1.50:8787');

    final progress = ReadingProgress(
      bookId: '山谷来信',
      chapterId: 'C001',
      edition: 'V1',
      pageIndex: 2,
      scrollOffset: 120.5,
      updatedAt: DateTime.utc(2026, 12, 22, 10, 0),
    );
    await storage.saveProgress(progress);
    final loadedProgress = await storage.loadAllProgress();
    expect(loadedProgress['山谷来信']?.pageIndex, 2);
    expect(loadedProgress['山谷来信']?.edition, 'V1');
  });
}

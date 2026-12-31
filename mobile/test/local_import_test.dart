import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:archive/archive.dart';
import 'package:crypto/crypto.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:openbook_mobile/data/local_storage.dart';
import 'package:openbook_mobile/models/reader_models.dart';
import 'package:openbook_mobile/screens/bookshelf_screen.dart';
import 'package:openbook_mobile/services/git_sync_service.dart';
import 'package:openbook_mobile/services/local_import_service.dart';
import 'package:openbook_mobile/state/app_controller.dart';

Map<String, String> fixture(
  String folder, {
  String? readerId,
  String translation = '译文',
}) {
  final prefix = folder.isEmpty ? '' : '$folder/';
  return {
    '${prefix}数据/项目.json': jsonEncode({
      'title': folder.isEmpty ? '根目录书' : folder.split('/').last,
      'edition': 'V1',
      'source_language': 'en',
      'target_language': 'zh',
      if (readerId != null) 'reader_id': readerId,
    }),
    '${prefix}数据/原文/C001.json': jsonEncode([
      {'id': 'C001-B0001', 'kind': 'paragraph', 'text': 'Readable source.'},
    ]),
    '${prefix}数据/译文/zh/V1/C001.json': jsonEncode({'C001-B0001': translation}),
  };
}

Map<String, String> portable(String folder, {String chapter = 'C001', String id = 'portable-test'}) {
  final entries = {
    for (final entry in fixture(folder).entries)
      entry.key.replaceAll('C001.json', '$chapter.json'): entry.value,
  };
  final files = [
    for (final entry in entries.entries)
      {
        'path': entry.key.substring(folder.length + 1),
        'bytes': utf8.encode(entry.value).length,
        'sha256': sha256.convert(utf8.encode(entry.value)).toString(),
      }
  ];
  entries['$folder/manifest.json'] = jsonEncode({
    'schema': 1,
    'id': id,
    'edition': 'V1',
    'chapters': [chapter],
    'bytes': files.fold<int>(0, (n, f) => n + (f['bytes'] as int)),
    'files': files,
  });
  return entries;
}

Uint8List zip(Map<String, String> entries) {
  final archive = Archive();
  for (final entry in entries.entries) {
    final data = utf8.encode(entry.value);
    archive.addFile(ArchiveFile(entry.key, data.length, data));
  }
  return Uint8List.fromList(ZipEncoder().encode(archive));
}

class _TestController extends AppController {
  _TestController(LocalStorage storage) : super(storage: storage);
  @override
  bool get isLoading => false;
}

class _Picker extends LocalImportService {
  _Picker(this.bytes);
  final Uint8List? bytes;
  @override
  Future<Uint8List?> pickArchive() async => bytes;
}

void main() {
  const service = LocalImportService();
  late Directory root;
  late LocalStorage storage;
  setUp(() async {
    root = await Directory.systemTemp.createTemp('openbook_import_test');
    storage = LocalStorage(rootDir: root);
    await storage.ensureDirectories();
  });
  tearDown(() async {
    await root.delete(recursive: true);
  });

  test('root and nested books are private, readable and persist', () async {
    expect(
      await service.importArchive(zip(fixture('')), booksDir: storage.booksDir),
      ['根目录书'],
    );
    expect(
      await service.importArchive(
        zip({...fixture('outer/甲'), ...fixture('outer/乙')}),
        booksDir: storage.booksDir,
      ),
      unorderedEquals(['甲', '乙']),
    );
    final books = await LocalStorage(rootDir: root).listBooks();
    expect(
      books.map((book) => book.title),
      unorderedEquals(['根目录书', '甲', '乙']),
    );
    expect(books.every((book) => book.catalogSource == null), isTrue);
    for (final book in books) {
      final chapter = storage.parser.loadChapter(book, 'C001');
      expect(chapter.blocks.single.sourceText, 'Readable source.');
      expect(chapter.blocks.single.translatedText, '译文');
    }
    expect(storage.reposFile.existsSync(), isFalse);
  });

  test(
    'duplicate ID/name and legacy overwrite are rejected; old content intact',
    () async {
      final first = zip(fixture('书', readerId: 'b0123456789ab'));
      await service.importArchive(first, booksDir: storage.booksDir);
      for (final entries in [
        fixture('书', translation: 'bad overwrite'),
        fixture('不同目录', readerId: 'b0123456789ab'),
      ]) {
        await expectLater(
          service.importArchive(zip(entries), booksDir: storage.booksDir),
          throwsA(isA<GitSyncException>()),
        );
      }
      await expectLater(
        const GitSyncService().extractAndApplyArchiveBytes(
          zip(fixture('书', translation: 'legacy overwrite')),
          booksDir: storage.booksDir,
          source: GitRepoSource.defaultPreset(),
        ),
        throwsA(isA<GitSyncException>()),
      );
      final book = (await storage.listBooks()).single;
      expect(
        storage.parser.loadChapter(book, 'C001').blocks.single.translatedText,
        '译文',
      );
    },
  );

  test('bad books, duplicates, traversal, malformed ZIP, size forgery leave no partial batch', () async {
    final valid = fixture('甲');
    final broken = fixture('乙')..['乙/数据/原文/C001.json'] = '{}';
    final cases = <Uint8List>[
      zip({...valid, ...broken}),
      zip({...valid, ...fixture('folder/甲')}),
      zip({...valid, '../traversal.txt': 'no'}),
      zip({...valid, 'C:/bad': 'no'}),
      zip({...valid, 'foo': 'first', 'FOO': 'second'}),
      Uint8List.fromList([1, 2, 3]),
    ];
    final forged = zip(valid);
    final data = ByteData.sublistView(forged);
    for (var i = 0; i + 46 <= forged.length; i++) {
      if (data.getUint32(i, Endian.little) == 0x02014b50) {
        data.setUint32(i + 24, 1, Endian.little);
        break;
      }
    }
    cases.add(forged);
    final forgedLocal = zip(valid);
    final localHeader = ByteData.sublistView(forgedLocal);
    localHeader.setUint32(22, 1, Endian.little);
    cases.add(forgedLocal);
    cases.add(zip({...valid, 'broken/数据/项目.json': '{}'}));

    for (final bytes in cases) {
      await expectLater(
        service.importArchive(bytes, booksDir: storage.booksDir),
        throwsA(anything),
      );
      expect(await storage.listBooks(), isEmpty);
      expect(
        root.listSync().where((e) => e.path.contains('.local_import_')),
        isEmpty,
      );
    }
    expect(File('${root.parent.path}/traversal.txt').existsSync(), isFalse);
    await service.importArchive(zip(valid), booksDir: storage.booksDir);
    expect((await storage.listBooks()).single.title, '甲');
  });

  test(
    'legacy apply and local import share a book-directory write lock',
    () async {
      final release = GitSyncService.lockLibrary(storage.booksDir);
      try {
        await expectLater(
          service.importArchive(
            zip(fixture('本机书')),
            booksDir: storage.booksDir,
          ),
          throwsA(isA<GitSyncException>()),
        );
        await expectLater(
          const GitSyncService().extractAndApplyArchiveBytes(
            zip(fixture('网络书')),
            booksDir: storage.booksDir,
            source: GitRepoSource.defaultPreset(),
          ),
          throwsA(isA<GitSyncException>()),
        );
        expect(await storage.listBooks(), isEmpty);
      } finally {
        release();
      }
      await service.importArchive(
        zip(fixture('本机书')),
        booksDir: storage.booksDir,
      );
      expect((await storage.listBooks()).single.title, '本机书');
    },
  );

  test('portable manifest checks hashes with valid regenerated ZIP CRC', () async {
    const folder = '便携书';
    final book = portable(folder);
    final manifestPath = '$folder/manifest.json';
    final path = '$folder/数据/译文/zh/V1/C001.json';
    await service.importArchive(zip(fixture('旧书')), booksDir: storage.booksDir);
    Map<String, String> changeManifest(void Function(Map) update) {
      final changed = Map<String, String>.from(book);
      final manifest = jsonDecode(changed[manifestPath]!) as Map;
      update(manifest);
      changed[manifestPath] = jsonEncode(manifest);
      return changed;
    }
    final wrongCase = Map<String, String>.from(book);
    wrongCase['$folder/Manifest.json'] = wrongCase.remove(manifestPath)!;
    for (final entries in [
      {...book, path: jsonEncode({'C001-B0001': '坏文'})}, // same length, new CRC
      {...book, '$folder/数据/额外/未登记.json': '{}'},
      Map<String, String>.from(book)..remove(path),
      changeManifest((m) => m['bytes'] = 1),
      changeManifest((m) => m['chapters'] = ['C002']),
      changeManifest((m) => m['edition'] = 'INVALID'),
      changeManifest((m) => (m['files'] as List)[0]['path'] = '../escape'),
      changeManifest((m) => (m['files'] as List)[1]['path'] = (m['files'] as List)[0]['path']),
      wrongCase,
      {...book, manifestPath: 'not valid JSON'},
    ]) {
      await expectLater(service.importArchive(zip(entries), booksDir: storage.booksDir), throwsA(anything));
      final books = await storage.listBooks();
      expect(books.single.title, '旧书');
      expect(storage.parser.loadChapter(books.single, 'C001').blocks.single.translatedText, '译文');
    }
    expect(await service.importArchive(zip(book), booksDir: storage.booksDir), [folder]);
    final imported = (await storage.listBooks()).firstWhere((b) => b.title == folder);
    expect(storage.parser.loadChapter(imported, 'C001').blocks.single.translatedText, '译文');
    expect(File(imported.dirPath + '/manifest.json').readAsStringSync(), book[manifestPath]);
    // Existing copy is not overwritten even with an internally consistent package.
    await expectLater(service.importArchive(zip(book), booksDir: storage.booksDir), throwsA(isA<GitSyncException>()));
  });

  test('portable manifest ID is unique across private folders and batch, not legacy', () async {
    final original = portable('第一目录');
    await service.importArchive(zip(original), booksDir: storage.booksDir);
    final preexisting = (await storage.listBooks()).single;
    await expectLater(
      service.importArchive(zip(portable('另一目录')), booksDir: storage.booksDir),
      throwsA(isA<GitSyncException>()),
    );
    await expectLater(
      service.importArchive(zip({...portable('甲', id: 'batch-id'), ...portable('乙', id: 'batch-id')}),
          booksDir: storage.booksDir),
      throwsA(isA<GitSyncException>()),
    );
    expect((await storage.listBooks()).single.id, preexisting.id);
    expect(storage.parser.loadChapter(preexisting, 'C001').blocks.single.translatedText, '译文');
    // Two genuinely distinct portable books and old no-manifest archives remain valid.
    await service.importArchive(zip(portable('新书', id: 'distinct-id')), booksDir: storage.booksDir);
    await service.importArchive(zip(fixture('旧书')), booksDir: storage.booksDir);
    expect((await storage.listBooks()).map((b) => b.title),
        unorderedEquals(['第一目录', '新书', '旧书']));
  });

  test('portable chapter identifiers preserve Unicode but reject dots and excessive length', () async {
    for (final chapter in ['C.001', List.filled(129, 'a').join()]) {
      await expectLater(
        service.importArchive(zip(portable('坏章节', chapter: chapter)), booksDir: storage.booksDir),
        throwsA(isA<GitSyncException>()),
      );
      expect(await storage.listBooks(), isEmpty);
    }
    await service.importArchive(zip(portable('Unicode书', chapter: '序章一')), booksDir: storage.booksDir);
    final book = (await storage.listBooks()).single;
    expect(book.chapterIds, ['序章一']);
    expect(storage.parser.loadChapter(book, '序章一').blocks.single.translatedText, '译文');
  });

  testWidgets(
    'private shelf Settings opens offline import; cancellation writes nothing',
    (tester) async {
      final ctrl = _TestController(storage);
      addTearDown(ctrl.dispose);
      await tester.pumpWidget(
        MaterialApp(
          home: BookshelfScreen(controller: ctrl, localImport: _Picker(null)),
        ),
      );
      await tester.tap(find.byKey(const Key('shelf_reading_settings_button')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('shelf_import_local')));
      await tester.pumpAndSettle();
      expect(await storage.listBooks(), isEmpty);
      expect(find.text('私人书架 · 0 本'), findsOneWidget);
    },
  );

  testWidgets('actual Settings entry imports readable ZIP to private shelf', (
    tester,
  ) async {
    final ctrl = _TestController(storage);
    addTearDown(ctrl.dispose);
    await tester.pumpWidget(
      MaterialApp(
        home: BookshelfScreen(
          controller: ctrl,
          localImport: _Picker(zip(fixture('本机书'))),
        ),
      ),
    );
    await tester.tap(find.byKey(const Key('shelf_reading_settings_button')));
    await tester.pumpAndSettle();
    await tester.runAsync(() async {
      await tester.tap(find.byKey(const Key('shelf_import_local')));
      for (var i = 0; i < 200 && ctrl.books.isEmpty; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 10));
      }
    });
    await tester.pumpAndSettle();
    expect(ctrl.books.single.title, '本机书');
    expect(ctrl.books.single.catalogSource, isNull);
    expect(find.text('私人书架 · 1 本'), findsOneWidget);
    expect(
      storage.parser
          .loadChapter(ctrl.books.single, 'C001')
          .blocks
          .single
          .translatedText,
      '译文',
    );
  });
}

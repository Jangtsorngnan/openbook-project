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

  const legacy = GitRepoSource(
    id: 'default-openbook-library',
    name: 'OpenBook 官方书库',
    url: 'https://github.com/Jangtsorngnan/openbook-library',
  );
  const privateCustom = GitRepoSource(
    id: 'custom',
    name: '个人书库',
    url: 'https://example.org/team/private.zip',
    token: 'fake-custom-token',
    branch: 'dev',
  );

  Future<void> seedLegacySources(List<GitRepoSource> sources) async {
    final marker = File(p.join(storage.stateDir.path, '.repos_public_preset_v1'));
    if (marker.existsSync()) await marker.delete();
    // A legacy app wrote only the JSON list, not the new completion marker.
    await storage.reposFile.writeAsString(
      jsonEncode(sources.map((source) => source.toJson()).toList()),
    );
  }

  test(
    'fresh storage persists distinct token-free public demo preset',
    () async {
      final sources = await storage.loadRepos();
      expect(sources, hasLength(1));
      expect(sources.single.id, 'default-openbook-public-library');
      expect(sources.single.name, 'OpenBook 公开示例书库');
      expect(
        sources.single.url,
        'https://github.com/Jangtsorngnan/openbook-public-library',
      );
      expect(sources.single.token, isEmpty);
      expect(sources.single.lastSyncedAt, isNull);
      expect(sources.single.lastBookCount, 0);
      final firstSave = await storage.reposFile.readAsString();
      expect(
        (await storage.loadRepos()).single.toJson(),
        sources.single.toJson(),
      );
      expect(await storage.reposFile.readAsString(), firstSave);
    },
  );

  test(
    'only untouched legacy default is replaced in its original slot',
    () async {
      await seedLegacySources([privateCustom, legacy]);
      final migrated = await storage.loadRepos();
      expect(migrated.map((e) => e.id), [
        'custom',
        GitRepoSource.defaultRepoId,
      ]);
      expect(migrated.first.toJson(), privateCustom.toJson());
      expect(migrated.last.token, isEmpty);
      final saved = await storage.reposFile.readAsString();
      expect((await storage.loadRepos()).map((e) => e.id), [
        'custom',
        GitRepoSource.defaultRepoId,
      ]);
      expect(await storage.reposFile.readAsString(), saved);
      await seedLegacySources([legacy, privateCustom]);
      expect((await storage.loadRepos()).map((e) => e.id), [
        GitRepoSource.defaultRepoId,
        'custom',
      ]);
    },
  );

  test(
    'token, sync history, or customization preserve old source and selection',
    () async {
      final modified = [
        legacy.copyWith(token: 'fake-old-token'),
        legacy.copyWith(lastSyncedAt: DateTime.utc(2026, 12, 20)),
        legacy.copyWith(lastBookCount: 4),
        legacy.copyWith(name: '我的原书库'),
        legacy.copyWith(branch: 'private'),
        legacy.copyWith(url: 'https://example.org/custom.zip'),
      ];
      for (final source in modified) {
        await seedLegacySources([source, privateCustom]);
        final migrated = await storage.loadRepos();
        expect(migrated.map((e) => e.id), [
          source.id,
          privateCustom.id,
          GitRepoSource.defaultRepoId,
        ]);
        expect(migrated.first.toJson(), source.toJson());
        expect(migrated[1].toJson(), privateCustom.toJson());
        expect(migrated.last.toJson(), GitRepoSource.defaultPreset().toJson());
        expect(
          (await storage.loadRepos()).map((e) => e.toJson()).toList(),
          migrated.map((e) => e.toJson()).toList(),
        );
      }
    },
  );

  test('existing custom ID collision never redirects a credential or duplicates preset', () async {
    final collision = privateCustom.copyWith(id: GitRepoSource.defaultRepoId);
    await seedLegacySources([collision, privateCustom]);
    final migrated = await storage.loadRepos();
    expect(migrated.map((e) => e.id), [
      collision.id,
      privateCustom.id,
      '${GitRepoSource.defaultRepoId}-2',
    ]);
    expect(migrated.first.toJson(), collision.toJson());
    expect(migrated.last.token, isEmpty);
    expect(migrated.last.url, GitRepoSource.defaultRepoUrl);
    expect(
      (await storage.loadRepos()).map((e) => e.toJson()).toList(),
      migrated.map((e) => e.toJson()).toList(),
    );
  });

  test(
    'migration retains unknown metadata and locally downloaded files',
    () async {
      final old = legacy.copyWith(
        token: 'fake-old-token',
        lastSyncedAt: DateTime.utc(2026, 12, 21),
        lastBookCount: 1,
      );
      final raw = {...old.toJson(), 'extraField': 'preserve-me'};
      await storage.reposFile.writeAsString(jsonEncode([raw]));
      final dataDir = Directory(
        p.join(storage.booksDir.path, '私有书', '数据', '原文'),
      );
      await dataDir.create(recursive: true);
      final sentinel = File(p.join(dataDir.path, 'C001.json'));
      await sentinel.writeAsString('local private content');
      await storage.loadRepos();
      final saved = jsonDecode(await storage.reposFile.readAsString()) as List;
      expect(saved.first, raw);
      expect(saved.last['token'], '');
      expect(await sentinel.readAsString(), 'local private content');
    },
  );

  test('explicit public preset deletion and then empty catalog stay deleted on reload', () async {
    final private = legacy.copyWith(token: 'fake-private-token', lastBookCount: 1);
    await seedLegacySources([private, privateCustom]);
    final migrated = await storage.loadRepos();
    expect(migrated.last.id, GitRepoSource.defaultRepoId);
    await storage.saveRepos(
      migrated.where((source) => source.id != GitRepoSource.defaultRepoId).toList(),
    );
    final restarted = LocalStorage(rootDir: tempRoot, parser: parser);
    expect((await restarted.loadRepos()).map((repo) => repo.toJson()).toList(),
        [private.toJson(), privateCustom.toJson()]);
    // Empty is a user's valid saved state, not a fresh install.
    await restarted.saveRepos([]);
    expect(await LocalStorage(rootDir: tempRoot).loadRepos(), isEmpty);
    expect(jsonDecode(await storage.reposFile.readAsString()), isEmpty);
    expect(await LocalStorage(rootDir: tempRoot).loadRepos(), isEmpty);
  });

  test('already empty pre-migration catalog remains empty', () async {
    await seedLegacySources([]);
    expect(await storage.loadRepos(), isEmpty);
    expect(await LocalStorage(rootDir: tempRoot).loadRepos(), isEmpty);
    expect(jsonDecode(await storage.reposFile.readAsString()), isEmpty);
  });

  test('malformed source record is not overwritten during fallback', () async {
    const bad = '[{"id":';
    await storage.reposFile.writeAsString(bad);
    expect((await storage.loadRepos()).single.id, GitRepoSource.defaultRepoId);
    expect(await storage.reposFile.readAsString(), bad);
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
    for (final sub in const <String>['原文', '译文/zh/V1', '译文/zh/V2', '译文/zh/V3', '译文/zh/初校', '资源']) {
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

    await File(p.join(dataDir.path, '译文/zh/V1', 'C001.json')).writeAsString(
      jsonEncode(<String, String>{
        'C001-B0001': '标题 V1',
        'C001-B0002': '二段 V1',
        'C001-B0003': '引文 V1',
      }),
    );
    await File(p.join(dataDir.path, '译文/zh/V2', 'C001.json')).writeAsString(
      jsonEncode(<String, String>{
        'C001-B0002': '二段 V2',
      }),
    );
    await File(p.join(dataDir.path, '译文/zh/V3', 'C001.json')).writeAsString(
      jsonEncode(<String, String>{
        'C001-B0001': '标题 V3',
      }),
    );
    await File(p.join(dataDir.path, '译文/zh/初校', 'C001.json')).writeAsString(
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

  test('known languages are only advertised for readable editions and never cross-fallback', () {
    final book = Directory(p.join(tempRoot.path, 'multi'));
    final data = Directory(p.join(book.path, '数据'));
    void write(String name, Object value) {
      final file = File(p.join(data.path, name));
      file.parent.createSync(recursive: true);
      file.writeAsStringSync(jsonEncode(value));
    }

    write('项目.json', {
      'title': 'multi',
      'source_language': 'English',
      'target_language': '中文',
      'edition': 'V5',
      'edition_languages': {
        'V3': 'ja',
        'V4': 'English',
        'V5': 'fr',
        'V6': null,
      },
    });
    write('原文/C001.json', {
      'blocks': [
        {'id': 'a', 'kind': 'paragraph', 'text': 'one'},
        {'id': 'b', 'kind': 'paragraph', 'text': 'two'},
        {'id': 'fig', 'kind': 'figure'},
      ],
    });
    write('译文/zh/V1/C001.json', {'a': '译一', 'b': '译二'});
    write('译文/zh/V2/C001.json', {});
    write('译文/ja/V3/C001.json', {'a': '訳一'});
    write('译文/en/V4/C001.json', {
      'a': ' ',
      'unmatched': 'not readable',
      'fig': 'caption',
    });
    write('译文/fr/V5/C999.json', {'a': 'orphan'});
    write('译文/und/V6/C001.json', {'a': 'unknown translation'});
    final summary = parser.parseBookSummary(book)!;
    expect(summary.sourceLanguage, 'en');
    expect(summary.editions, ['V1', 'V2', 'V3', 'V4', 'V5', 'V6']);
    expect(summary.readableEditions, ['V1', 'V2', 'V3', 'V6']);
    expect(summary.editionLanguages, {
      'V1': 'zh',
      'V2': 'zh',
      'V3': 'ja',
      'V4': 'en',
      'V5': 'fr',
    });
    expect(summary.translationLanguages, ['ja', 'zh']);
    expect(summary.readableLanguages, {'en', 'ja', 'zh'});
    expect(summary.languageGroups, ['en', 'fr', 'ja', 'zh', '']);
    expect(summary.defaultEdition, 'V5');
    expect(summary.editionsForLanguage('zh'), ['V1', 'V2']);
    expect(
      parser
          .loadChapter(summary, 'C001', edition: 'V2')
          .blocks[1]
          .translatedText,
      '译二',
    );
    expect(
      parser
          .loadChapter(summary, 'C001', edition: 'V3')
          .blocks[1]
          .hasTranslation,
      isFalse,
    );
    expect(
      parser
          .loadChapter(summary, 'C001', edition: 'V6')
          .blocks[1]
          .hasTranslation,
      isFalse,
    );
    expect(summary.languageSummary(), '原 英 · 译 中 日');
    write('项目.json', {'title': 'path-derived languages'});
    final pathDerived = parser.parseBookSummary(book)!;
    expect(pathDerived.languageSummary(), '译 中 日');
    expect(pathDerived.readableLanguages, {'zh', 'ja'});
    expect(pathDerived.editionsForLanguage(''), ['V6']);
    expect(pathDerived.editionsForLanguage('zh'), ['V1', 'V2']);

    Directory singleEditionBook(
      String title,
      String language,
      String edition,
      Map<String, dynamic> metadata,
    ) {
      final single = Directory(p.join(tempRoot.path, title));
      void writeSingle(String name, Object value) {
        final file = File(p.join(single.path, '数据', name));
        file.parent.createSync(recursive: true);
        file.writeAsStringSync(jsonEncode(value));
      }
      writeSingle('项目.json', {'title': title, ...metadata});
      writeSingle('原文/C001.json', {
        'blocks': [
          {'id': 'a', 'kind': 'paragraph', 'text': '原文'},
        ],
      });
      writeSingle('译文/$language/$edition/C001.json', {'a': '译文'});
      return single;
    }

    final unknown = parser.parseBookSummary(
      singleEditionBook('unknown', 'und', 'V6', {}),
    )!;
    expect(unknown.languageSummary(), isEmpty);
    expect(unknown.readableLanguages, isEmpty);
    expect(unknown.editionsForLanguage(''), ['V6']);
    expect(unknown.readableEditions, ['V6']);
    final sameLanguage = parser.parseBookSummary(
      singleEditionBook('same language', 'zh', 'V1', {
        'source_language': 'zh',
        'target_language': 'zh',
      }),
    )!;
    expect(sameLanguage.languageSummary(), '原/译 中');
    expect(sameLanguage.readableLanguages, {'zh'});
    expect(
      summary.copyWith(author: 'new').editionLanguages,
      summary.editionLanguages,
    );
    expect(summary.copyWith(author: 'new').sourceLanguage, 'en');
  });

  test('independent version marker prevents inherited translation and false readability', () {
    final book = Directory(p.join(tempRoot.path, 'snapshot'));
    final data = Directory(p.join(book.path, '数据'));
    void write(String name, Object value) {
      final file = File(p.join(data.path, name));
      file.parent.createSync(recursive: true);
      file.writeAsStringSync(jsonEncode(value));
    }
    write('项目.json', {'title': 'snapshot', 'edition': 'V2', 'target_language': 'zh'});
    write('原文/C001.json', {'blocks': [
      {'id': 'q', 'kind': 'paragraph', 'text': 'source Q'},
      {'id': 'r', 'kind': 'paragraph', 'text': 'source R'},
    ]});
    write('译文/zh/V1/C001.json', {'q': '旧译 Q', 'r': '旧译 R'});
    write('译文/zh/V2/C001.json', {'q': '', 'r': '新译 R'});
    var summary = parser.parseBookSummary(book)!;
    expect(summary.readableEditions, ['V1', 'V2']);
    expect(parser.loadChapter(summary, 'C001', edition: 'V2').blocks.first.translatedText, '旧译 Q');

    write('参考/版本继承/V2.json', {});
    summary = parser.parseBookSummary(book)!;
    expect(summary.readableEditions, ['V1', 'V2']);
    final snapshot = parser.loadChapter(summary, 'C001', edition: 'V2');
    expect(snapshot.blocks.first.hasTranslation, isFalse);
    expect(snapshot.blocks.last.translatedText, '新译 R');
    expect(parser.loadChapter(summary, 'C001', edition: 'V1').blocks.first.translatedText, '旧译 Q');

    // Empty independent editions remain selectable, but no longer advertise readability.
    write('译文/zh/V2/C001.json', {'q': '', 'r': ' '});
    summary = parser.parseBookSummary(book)!;
    expect(summary.editions, ['V1', 'V2']);
    expect(summary.defaultEdition, 'V2');
    expect(summary.readableEditions, ['V1']);
    expect(parser.loadChapter(summary, 'C001', edition: 'V2').blocks.every((b) => !b.hasTranslation), isTrue);
    File(p.join(data.path, '参考', '版本继承', 'V2.json')).deleteSync();
    summary = parser.parseBookSummary(book)!;
    expect(summary.readableEditions, ['V1', 'V2']);
    expect(parser.loadChapter(summary, 'C001', edition: 'V2').blocks.first.translatedText, '旧译 Q');
  });

  Directory previousDir(File target) => Directory(
    p.join(target.parent.path, '.${p.basename(target.path)}.openbook-previous'),
  );
  File previousFile(File target) => File(p.join(previousDir(target).path, 'previous'));

  void markOwned(Directory dir, File target) {
    dir.createSync(recursive: true);
    File(p.join(dir.path, 'openbook-owner')).writeAsStringSync(
      'OpenBook atomic storage v1\n${p.normalize(target.absolute.path)}\n',
    );
  }

  test('replacement errors preserve exact previous settings bytes', () async {
    await storage.saveSettings(const AppSettings(fontSize: 20));
    final oldBytes = await storage.settingsFile.readAsBytes();
    for (final removeLive in [false, true]) {
      var calls = 0;
      final failing = LocalStorage(
        rootDir: tempRoot,
        replaceFileForTesting: (payload, target) {
          calls++;
          expect(target.readAsBytesSync(), oldBytes);
          expect(previousFile(target).readAsBytesSync(), oldBytes);
          expect(jsonDecode(payload.readAsStringSync())['fontSize'], 30);
          if (removeLive) target.deleteSync();
          throw const FileSystemException('injected rename failure');
        },
      );
      await expectLater(
        failing.saveSettings(const AppSettings(fontSize: 30)),
        throwsA(isA<FileSystemException>()),
      );
      expect(calls, 1);
      final restarted = LocalStorage(rootDir: tempRoot);
      expect((await restarted.loadSettings()).fontSize, 20);
      expect(await storage.settingsFile.readAsBytes(), oldBytes);
      expect(previousDir(storage.settingsFile).existsSync(), isFalse);
    }
    await storage.saveSettings(const AppSettings(fontSize: 24));
    expect((await storage.loadSettings()).fontSize, 24);
    expect(previousDir(storage.settingsFile).existsSync(), isFalse);
    expect(storage.stateDir.listSync().whereType<Directory>()
      .where((d) => p.basename(d.path).contains('.openbook-write-')), isEmpty);
  });

  test('restart restores missing targets and discards uncommitted payloads', () async {
    await storage.saveSettings(const AppSettings(fontSize: 21));
    final favoriteFile = File(p.join(storage.stateDir.path, 'favorites.json'));
    await storage.saveFavorites({'local-1': '私人书'});
    await storage.saveRepos([privateCustom]);
    await storage.saveProgress(ReadingProgress(
      bookId: 'local-1', chapterId: 'C001', edition: 'V1',
      pageIndex: 3, updatedAt: DateTime.utc(2026),
    ));
    for (final target in [storage.settingsFile, favoriteFile,
      storage.reposFile, storage.progressFile]) {
      final previous = previousFile(target);
      markOwned(previousDir(target), target);
      target.renameSync(previous.path);
      final stage = target.parent.createTempSync(
        '.${p.basename(target.path)}.openbook-write-',
      );
      markOwned(stage, target);
      File(p.join(stage.path, 'payload')).writeAsStringSync('incomplete');
    }
    final restarted = LocalStorage(rootDir: tempRoot);
    expect((await restarted.loadSettings()).fontSize, 21);
    expect(restarted.loadFavorites(), {'local-1': '私人书'});
    expect((await restarted.loadRepos()).single.toJson(), privateCustom.toJson());
    expect((await restarted.loadAllProgress())['local-1']?.pageIndex, 3);
    expect(storage.stateDir.listSync().whereType<Directory>()
      .where((d) => p.basename(d.path).contains('.openbook-write-')), isEmpty);
    // If a commit completed but the old backup was not cleaned, the live file
    // wins. A restart cannot revert a successful save.
    await storage.saveSettings(const AppSettings(fontSize: 26));
    markOwned(previousDir(storage.settingsFile), storage.settingsFile);
    previousFile(storage.settingsFile).writeAsStringSync('{"fontSize": 18}');
    expect((await LocalStorage(rootDir: tempRoot).loadSettings()).fontSize, 26);
    expect(previousDir(storage.settingsFile).existsSync(), isFalse);
  });

  test('book discovery restores interrupted local project metadata', () async {
    await storage.seedDemoBookIfNeeded();
    final book = (await storage.listBooks()).single;
    final project = File(p.join(book.dirPath, '数据', '项目.json'));
    final original = project.readAsBytesSync();
    markOwned(previousDir(project), project);
    project.renameSync(previousFile(project).path);
    final restarted = LocalStorage(rootDir: tempRoot);
    final books = await restarted.listBooks();
    expect(books.single.id, book.id);
    expect(project.readAsBytesSync(), original);
    expect(previousDir(project).existsSync(), isFalse);
  });

  test('book discovery preserves user staging lookalikes, unknown contents and symlinks', () async {
    await storage.seedDemoBookIfNeeded();
    final book = (await storage.listBooks()).single;
    final project = File(p.join(book.dirPath, '数据', '项目.json'));
    final prefix = '.${p.basename(project.path)}.openbook-write-';
    final userDir = Directory(p.join(project.parent.path, '${prefix}personal'));
    final nested = Directory(p.join(userDir.path, 'nested'))..createSync(recursive: true);
    final unrelated = File(p.join(userDir.path, 'unrelated.txt'))..writeAsStringSync('keep');
    final nestedFile = File(p.join(nested.path, 'notes.txt'))..writeAsStringSync('keep nested');
    final ambiguous = Directory(p.join(project.parent.path, '${prefix}ambiguous'));
    markOwned(ambiguous, project);
    final ambiguousFile = File(p.join(ambiguous.path, 'payload'))..writeAsStringSync('keep all');
    final extra = File(p.join(ambiguous.path, 'unrelated.txt'))..writeAsStringSync('keep extra');
    // A correctly marked directory with only known regular files may be cleaned.
    final owned = project.parent.createTempSync(prefix);
    markOwned(owned, project);
    File(p.join(owned.path, 'payload')).writeAsStringSync('discard');
    if (!Platform.isWindows) {
      final linked = Directory(p.join(project.parent.path, '${prefix}linked'));
      markOwned(linked, project);
      Link(p.join(linked.path, 'payload')).createSync(unrelated.path);
      Link(p.join(project.parent.path, '${prefix}directory-link')).createSync(userDir.path);
    }
    await LocalStorage(rootDir: tempRoot).listBooks();
    expect(unrelated.readAsStringSync(), 'keep');
    expect(nestedFile.readAsStringSync(), 'keep nested');
    expect(ambiguousFile.readAsStringSync(), 'keep all');
    expect(extra.readAsStringSync(), 'keep extra');
    expect(owned.existsSync(), isFalse);
    if (!Platform.isWindows) {
      expect(Link(p.join(project.parent.path, '${prefix}linked', 'payload')).existsSync(), isTrue);
      expect(Link(p.join(project.parent.path, '${prefix}directory-link')).existsSync(), isTrue);
    }
  });

  test('unowned fixed backup file is neither removed nor overwritten', () async {
    await storage.seedDemoBookIfNeeded();
    final book = (await storage.listBooks()).single;
    final project = File(p.join(book.dirPath, '数据', '项目.json'));
    final original = project.readAsBytesSync();
    final collision = File(previousDir(project).path)..writeAsStringSync('user file');
    final restarted = LocalStorage(rootDir: tempRoot);
    expect((await restarted.listBooks()).single.id, book.id);
    expect(collision.readAsStringSync(), 'user file');
    await expectLater(
      restarted.updateBookMetadata(
        bookDirPath: book.dirPath, author: 'new author', isbn: '', tags: [],
      ),
      throwsA(isA<FileSystemException>()),
    );
    expect(collision.readAsStringSync(), 'user file');
    expect(project.readAsBytesSync(), original);

    collision.deleteSync();
    // Even an exact marker is insufficient if unknown contents are present.
    markOwned(previousDir(project), project);
    previousFile(project).writeAsBytesSync(original);
    final unknown = File(p.join(previousDir(project).path, 'unrelated.txt'))
      ..writeAsStringSync('user directory');
    expect((await LocalStorage(rootDir: tempRoot).listBooks()).single.id, book.id);
    await expectLater(
      restarted.updateBookMetadata(
        bookDirPath: book.dirPath, author: 'other author', isbn: '', tags: [],
      ),
      throwsA(isA<FileSystemException>()),
    );
    expect(unknown.readAsStringSync(), 'user directory');
    expect(previousFile(project).readAsBytesSync(), original);
    expect(project.readAsBytesSync(), original);
  });

  test('concurrent progress saves from multiple storage instances retain every book', () async {
    await Future.wait([
      for (var i = 0; i < 40; i++)
        LocalStorage(rootDir: tempRoot).saveProgress(ReadingProgress(
          bookId: 'book-$i', chapterId: 'C001', edition: 'V1',
          pageIndex: i, updatedAt: DateTime.utc(2026),
        )),
    ]);
    final resumed = await LocalStorage(rootDir: tempRoot).loadAllProgress();
    expect(resumed.length, 40);
    for (var i = 0; i < 40; i++) {
      expect(resumed['book-$i']?.pageIndex, i);
    }
    expect(previousDir(storage.progressFile).existsSync(), isFalse);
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

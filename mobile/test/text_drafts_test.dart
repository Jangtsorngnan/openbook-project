import 'dart:convert';
import 'dart:io';

import 'package:crypto/crypto.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:openbook_mobile/data/local_storage.dart';
import 'package:openbook_mobile/data/openbook_parser.dart';
import 'package:openbook_mobile/data/text_drafts.dart';
import 'package:openbook_mobile/screens/reader_screen.dart';
import 'package:openbook_mobile/services/catalog_service.dart';
import 'package:openbook_mobile/state/app_controller.dart';
import 'package:path/path.dart' as p;

const chapterId = 'C001';
const blockId = 'C001-B0002';
const original = 'We reached the inn well after dark.';
const translation = '我们到旅店时天已经黑了。';

void writeJson(Directory dir, String rel, Object data) {
  final file = File(p.join(dir.path, rel));
  file.parent.createSync(recursive: true);
  file.writeAsStringSync(jsonEncode(data), flush: true);
}

void seed(Directory dir) {
  writeJson(dir, '数据/项目.json', {
    'title': '测试',
    'edition': 'V1',
    'source_language': 'en',
    'target_language': 'zh',
  });
  writeJson(dir, '数据/原文/C001.json', [
    {'id': blockId, 'kind': 'paragraph', 'text': original},
  ]);
  writeJson(dir, '数据/译文/zh/V1/C001.json', {blockId: translation});
  writeJson(dir, '数据/译文/zh/V2/C001.json', {'unused': '其他译文'});
}

void main() {
  test('Personal drafts preserve downloaded hashes, isolate editions and same names, and export only a confirmed site ID', () {
    final root = Directory.systemTemp.createTempSync('draft-test-');
    addTearDown(() => root.deleteSync(recursive: true));
    const parser = OpenBookParser();
    final idA = CatalogService.localId(
      Uri.parse('https://a.example/catalog.json'),
      'same',
    );
    final idB = CatalogService.localId(
      Uri.parse('https://b.example/catalog.json'),
      'same',
    );
    final a = Directory(p.join(root.path, 'catalog-copies', idA));
    final b = Directory(p.join(root.path, 'catalog-copies', idB));
    final private = Directory(p.join(root.path, 'books', idA));
    for (final dir in [a, b, private]) {
      seed(dir);
    }
    Map<String, String> hashes() => {
      for (final file in a.listSync(recursive: true).whereType<File>())
        file.path: sha256.convert(file.readAsBytesSync()).toString(),
    };
    final before = hashes();
    final book = parser.parseBookSummary(a, catalogSource: '源A')!;
    final other = parser.parseBookSummary(b, catalogSource: '源B')!;
    final self = parser.parseBookSummary(private)!;
    final state = Directory(p.join(root.path, 'state'));
    final store = TextDraftStore(state, book, 'V1');
    final base = parser.loadChapter(book, chapterId, edition: 'V1');
    final block = base.blocks.single;
    store.save(chapterId, block, '新译文');
    expect(store.list().single.previous, translation);
    expect(
      store.overlay(base, store.list()).blocks.single.translatedText,
      '新译文',
    );
    expect(hashes(), before);
    expect(TextDraftStore(state, other, 'V1').list(), isEmpty);
    expect(TextDraftStore(state, self, 'V1').list(), isEmpty);
    expect(TextDraftStore(state, book, 'V2').list(), isEmpty);
    expect(
      TextDraftStore(state, book, 'V2').eligible(chapterId, block),
      isFalse,
    );
    expect(
      () => store.exportBundle(stationId: idA, confirmed: true),
      throwsFormatException,
    );
    expect(
      () => store.exportBundle(stationId: 'review-book-v1', confirmed: false),
      throwsFormatException,
    );
    final bundle = jsonDecode(
      store.exportBundle(stationId: 'review-book-v1', confirmed: true),
    ) as Map;
    expect(bundle['format'], 'open-book-library/revisions/2');
    expect(bundle['book'], {
      'id': 'review-book-v1',
      'title': '测试',
      'edition': 'V1',
    });
    expect(bundle['target'], 'V1');
    expect(bundle['changes'], [
      {
        'chapter': chapterId,
        'id': blockId,
        'previous': translation,
        'text': '新译文',
      },
    ]);
    expect(bundle['images'], isEmpty);
    expect(hashes(), before);
    final stale = store.list().single;
    store.save(chapterId, block, '再修订', existing: stale);
    expect(
      () => store.restore(chapterId, blockId, expected: stale),
      throwsStateError,
    );
    writeJson(a, '数据/译文/zh/V1/C001.json', {blockId: '底本更新'});
    final newBase = parser.loadChapter(book, chapterId, edition: 'V1');
    final pending = store.list().single;
    expect(store.conflict(pending, newBase.blocks.single), isTrue);
    expect(
      store.overlay(newBase, [pending]).blocks.single.translatedText,
      '底本更新',
    );
    expect(
      () => store.exportBundle(stationId: 'review-book-v1', confirmed: true),
      throwsStateError,
    );
    expect(
      () => store.save(chapterId, block, '陈旧修改', existing: pending),
      throwsStateError,
    );
    final updated = hashes();
    store.restore(chapterId, blockId, expected: pending);
    expect(store.list(), isEmpty);
    expect(hashes(), updated);
  });

  test(
    'One chapter with many drafts shares overlay and conflict validation',
    () {
      final root = Directory.systemTemp.createTempSync('draft-multi-');
      addTearDown(() => root.deleteSync(recursive: true));
      final dir = Directory(p.join(root.path, 'books', 'multi'));
      seed(dir);
      final source = [
        for (var i = 0; i < 24; i++)
          {'id': 'p$i', 'kind': 'paragraph', 'text': 'original $i'},
      ];
      final translated = {for (var i = 0; i < 24; i++) 'p$i': '译$i'};
      writeJson(dir, '数据/原文/C001.json', source);
      writeJson(dir, '数据/译文/zh/V1/C001.json', translated);
      const parser = OpenBookParser();
      final book = parser.parseBookSummary(dir)!;
      final store = TextDraftStore(
        Directory(p.join(root.path, 'state')),
        book,
        'V1',
      );
      final base = parser.loadChapter(book, chapterId, edition: 'V1');
      for (var i = 0; i < 24; i++) {
        store.save(chapterId, base.blocks[i], '改$i');
      }
      final drafts = store.list();
      final result = store.inspectChapter(base, drafts);
      expect(result.conflicts, 0);
      expect(result.chapter.blocks.map((b) => b.translatedText), [
        for (var i = 0; i < 24; i++) '改$i',
      ]);
      expect(
        (jsonDecode(
                  store.exportBundle(stationId: 'test', confirmed: true),
                )['changes']
                as List)
            .length,
        24,
      );
      translated['p2'] = '底本更新';
      writeJson(dir, '数据/译文/zh/V1/C001.json', translated);
      final changed = parser.loadChapter(book, chapterId, edition: 'V1');
      final conflicted = store.inspectChapter(changed, drafts);
      expect(conflicted.conflicts, 1);
      expect(conflicted.chapter.blocks[2].translatedText, '底本更新');
      expect(conflicted.chapter.blocks[3].translatedText, '改3');
      expect(
        () => store.exportBundle(stationId: 'test', confirmed: true),
        throwsStateError,
      );
    },
  );

  test('Chapter IDs cannot be saved if revisions/2 would reject them', () {
    final root = Directory.systemTemp.createTempSync('draft-id-boundary-');
    addTearDown(() => root.deleteSync(recursive: true));
    final dir = Directory(p.join(root.path, 'books', 'boundary'));
    seed(dir);
    final valid = 'C' + ('a' * 127), invalid = 'C' + ('a' * 128);
    for (final chapter in [valid, invalid]) {
      writeJson(dir, '数据/原文/$chapter.json', [
        {'id': blockId, 'kind': 'paragraph', 'text': original},
      ]);
      writeJson(dir, '数据/译文/zh/V1/$chapter.json', {blockId: translation});
    }
    const parser = OpenBookParser();
    final book = parser.parseBookSummary(dir)!;
    final store = TextDraftStore(
      Directory(p.join(root.path, 'state')),
      book,
      'V1',
    );
    final longBlock = parser
        .loadChapter(book, invalid, edition: 'V1')
        .blocks
        .single;
    expect(store.eligible(invalid, longBlock), isFalse);
    expect(() => store.save(invalid, longBlock, '拒绝写入'), throwsStateError);
    expect(store.list(), isEmpty);
    final validBlock = parser
        .loadChapter(book, valid, edition: 'V1')
        .blocks
        .single;
    store.save(valid, validBlock, '有效改稿');
    expect(store.list().single.chapter, valid);
    expect(
      store
          .overlay(parser.loadChapter(book, valid, edition: 'V1'), store.list())
          .blocks
          .single
          .translatedText,
      '有效改稿',
    );
  });

  testWidgets(
    'Reader starts locked; unlock, long press, save, reopen and restore',
    (tester) async {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      final root = Directory.systemTemp.createTempSync('draft-widget-');
      final storage = LocalStorage(rootDir: root);
      final controller = AppController(storage: storage);
      addTearDown(() async {
        controller.dispose();
        await root.delete(recursive: true);
      });
      await tester.runAsync(controller.initialize);
      final book = controller.books.first;
      final file = File(p.join(book.dirPath, '数据/译文/zh/V1/C001.json'));
      final hash = sha256.convert(file.readAsBytesSync()).toString();
      final old = const OpenBookParser()
          .loadChapter(book, 'C001', edition: 'V1')
          .blocks[1]
          .translatedText!;
      Widget reader() => MaterialApp(
        home: ReaderScreen(controller: controller, book: book),
      );
      await tester.pumpWidget(reader());
      await tester.pumpAndSettle();
      expect(find.byTooltip('解锁校订'), findsOneWidget);
      await tester.tap(find.byKey(const Key('reader_draft_lock')));
      await tester.pumpAndSettle();
      expect(find.byTooltip('锁定校订'), findsOneWidget);
      await tester.longPress(find.text(old));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('block_edit_draft_action')));
      await tester.pumpAndSettle();
      // Cancel must retain the old text and complete the closing animation
      // before the same dialog can be opened again.
      await tester.enterText(
        find.byKey(const Key('draft_text_input')),
        '取消的文本',
      );
      await tester.tap(find.text('取消'));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(find.text(old), findsOneWidget);
      expect(TextDraftStore(storage.stateDir, book, 'V1').list(), isEmpty);
      await tester.longPress(find.text(old));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('block_edit_draft_action')));
      await tester.pumpAndSettle();
      await tester.enterText(
        find.byKey(const Key('draft_text_input')),
        '本地校订文本',
      );
      await tester.tap(find.byKey(const Key('save_text_draft')));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(find.text('本地校订文本'), findsOneWidget);
      expect(sha256.convert(file.readAsBytesSync()).toString(), hash);
      // The export ID dialog formerly had the same early-disposal bug.
      await tester.tap(find.byKey(const Key('reader_settings_button')));
      await tester.pumpAndSettle();
      await tester.ensureVisible(find.byKey(const Key('export_text_drafts')));
      await tester.tap(find.byKey(const Key('export_text_drafts')));
      await tester.pumpAndSettle();
      await tester.enterText(
        find.byKey(const Key('draft_station_id')),
        'checked-target',
      );
      await tester.tap(find.text('取消'));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(find.text('本地校订文本'), findsOneWidget);
      await tester.pumpWidget(const MaterialApp(home: SizedBox()));
      await tester.pumpAndSettle();
      await tester.pumpWidget(reader());
      await tester.pumpAndSettle();
      expect(find.byTooltip('解锁校订'), findsOneWidget);
      expect(find.text('本地校订文本'), findsOneWidget);
      await tester.tap(find.byKey(const Key('reader_draft_lock')));
      await tester.pumpAndSettle();
      await tester.longPress(find.text('本地校订文本'));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('block_edit_draft_action')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('restore_text_draft')));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      expect(find.text(old), findsOneWidget);
      expect(TextDraftStore(storage.stateDir, book, 'V1').list(), isEmpty);
      expect(sha256.convert(file.readAsBytesSync()).toString(), hash);
      await tester.pumpWidget(const SizedBox());
      await tester.pumpAndSettle();
    },
  );
}

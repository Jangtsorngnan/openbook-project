import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:openbook_mobile/services/catalog_service.dart';
import 'package:openbook_mobile/models/reader_models.dart';
import 'package:openbook_mobile/app.dart';
import 'package:openbook_mobile/data/local_storage.dart';
import 'package:openbook_mobile/screens/git_sync_screen.dart';
import 'package:openbook_mobile/screens/reader_screen.dart';
import 'package:openbook_mobile/state/app_controller.dart';
import 'package:openbook_mobile/theme/app_theme.dart';
import 'package:path/path.dart' as p;

class _EmptyCatalogService extends CatalogService {
  @override
  Future<RegisteredCatalogs> loadRegistered({required String siteCatalogUrl,Directory? cacheDir,http.Client? client}) async => const RegisteredCatalogs([]);

  @override
  Future<List<CatalogBook>> load(
    GitRepoSource source, {
    http.Client? client,
    Directory? cacheDir,
    void Function()? onCached,
  }) async => [];
}

void main() {
  late Directory tempRoot;
  late LocalStorage storage;
  late AppController controller;

  setUp(() async {
    tempRoot = await Directory.systemTemp.createTemp('openbook_widget_test_');
    storage = LocalStorage(rootDir: tempRoot);
    controller = AppController(storage: storage);
    await controller.initialize();
  });

  tearDown(() async {
    controller.dispose();
    if (tempRoot.existsSync()) {
      await tempRoot.delete(recursive: true);
    }
  });

  test('Software E-Ink Theme enforces pure B&W, zero elevation, NoSplash, and zero route duration', () {
    final einkTheme = OpenBookTheme.build(einkMode: true);
    expect(einkTheme.scaffoldBackgroundColor, const Color(0xFFFFFFFF));
    expect(einkTheme.colorScheme.onSurface, const Color(0xFF000000));
    expect(einkTheme.colorScheme.primary, const Color(0xFF000000));
    expect(einkTheme.splashFactory, NoSplash.splashFactory);
    expect(einkTheme.cardTheme.elevation, 0);
    expect(einkTheme.appBarTheme.elevation, 0);

    final route = OpenBookTheme.route<void>(
      einkMode: true,
      builder: (_) => const SizedBox.shrink(),
    );
    expect(route, isA<ZeroDurationPageRoute<void>>());
    expect(
      (route as ZeroDurationPageRoute<void>).transitionDuration,
      Duration.zero,
    );
  });

  testWidgets('Private shelf exposes import and subscription without a third shelf', (tester) async {
    tester.view.physicalSize = const Size(320, 844);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(OpenBookApp(controller: controller));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('private_import_subscribe')));
    await tester.pumpAndSettle();
    expect(find.text('导入本地书稿'), findsOneWidget);
    expect(find.text('订阅书库'), findsOneWidget);
    await tester.tap(find.text('订阅书库'));
    await tester.pumpAndSettle();
    expect(find.byType(GitSyncScreen), findsOneWidget);
    expect(find.text('自定义来源'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets(
    'Private shelf keeps legacy favorites and reading progress while remembering display mode',
    (tester) async {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      final book = controller.books.first;
      await tester.runAsync(() async {
        await controller.toggleFavorite(book.id, book.title);
        await controller.saveReadingProgress(
          ReadingProgress(
            bookId: book.id,
            chapterId: 'C001',
            edition: 'V1',
            scrollOffset: 18,
            updatedAt: DateTime.now(),
          ),
        );
        await controller.updateSettings(
          controller.settings.copyWith(shelfListMode: true),
        );
      });
      await tester.pumpWidget(OpenBookApp(controller: controller));
      await tester.pumpAndSettle();
      expect(find.byTooltip('我的收藏'), findsNothing);
      expect(find.byTooltip('所有本机书籍'), findsNothing);
      await tester.tap(find.byKey(const Key('advanced_search_toggle')));
      await tester.pumpAndSettle();
      final selected = tester.widget<ChoiceChip>(
        find.byKey(const Key('shelf_list_mode')),
      );
      expect(selected.selected, isTrue);
      await tester.tap(find.byKey(const Key('shelf_favorites_filter')));
      await tester.pumpAndSettle();
      expect(find.byKey(Key('book_card_${book.id}')), findsOneWidget);
      expect(controller.favorites[book.id], book.title);
      expect(controller.progressFor(book.id)?.scrollOffset, 18);
      final saved = await tester.runAsync(storage.loadSettings);
      expect(saved?.shelfListMode, isTrue);
    },
  );

  testWidgets(
    'Bookshelf displays demo book, 10 tags, search, e-ink toggle, and metadata editing',
    (tester) async {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      await tester.pumpWidget(OpenBookApp(controller: controller));
      await tester.pumpAndSettle();

      expect(find.text('OpenBook'), findsOneWidget);
      expect(find.text('山谷来信'), findsWidgets);
      expect(find.text('原 英 · 译 中'), findsOneWidget);
      expect(find.textContaining('章'), findsNothing);
      expect(find.text('V1'), findsNothing);
      expect(find.text('文学 (1)'), findsNothing);
      expect(find.byKey(const Key('tag_chip_历史')), findsNothing);
      await tester.tap(find.byKey(const Key('advanced_search_toggle')));
      await tester.pump();
      expect(find.text('文学 (1)'), findsOneWidget);
      expect(find.text('历史 (0)'), findsOneWidget);

      // Filter by tag with 0 books then clear.
      await tester.tap(find.byKey(const Key('tag_chip_历史')));
      await tester.pump();
      expect(find.text('当前标签筛选下暂无匹配书目'), findsOneWidget);

      await tester.tap(find.byKey(const Key('tag_chip_all')));
      await tester.pump();
      expect(find.text('山谷来信'), findsWidgets);

      // Offline exact content search appears only under Advanced; default searches book metadata.
      await tester.ensureVisible(find.byKey(const Key('exact_field_content')));
      await tester.tap(find.byKey(const Key('exact_field_content')));
      await tester.pump();
      await tester.enterText(find.byKey(const Key('search_input')), 'piano');
      await tester.pump();
      expect(find.textContaining('离线精确命中'), findsOneWidget);

      await tester.tap(find.byKey(const Key('clear_search_button')));
      await tester.pump();

      // Toggle Software E-Ink mode.
      expect(controller.settings.einkMode, isFalse);
      await tester.tap(find.byKey(const Key('shelf_reading_settings_button')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('shelf_eink_switch')));
      await tester.pumpAndSettle();
      expect(controller.settings.einkMode, isTrue);
      await tester.tap(find.text('完成'));
      await tester.pumpAndSettle();

      // Edit local book metadata & tags -> written back to 数据/项目.json.
      await tester.longPress(find.byKey(const Key('book_card_山谷来信')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('edit_meta_山谷来信')));
      await tester.pumpAndSettle();
      await tester.enterText(
        find.byKey(const Key('meta_author_input')),
        '山谷作者',
      );
      await tester.enterText(
        find.byKey(const Key('meta_isbn_input')),
        '978-7-100-99999-1',
      );
      await tester.tap(find.text('保存写回'));
      await tester.pumpAndSettle();

      expect(controller.books.first.author, '山谷作者');
      expect(controller.books.first.isbn, '978-7-100-99999-1');
    },
  );

  testWidgets(
    'Bookshelf expands additional languages; reader groups versions by language',
    (tester) async {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);
      final data = Directory(p.join(storage.booksDir.path, '多语测试', '数据'));
      Directory(p.join(data.path, '原文')).createSync(recursive: true);
      File(p.join(data.path, '项目.json')).writeAsStringSync(
        jsonEncode({
          'title': '多语测试',
          'author': '作者',
          'edition': 'V2',
          'source_language': 'en',
          'target_language': 'zh',
          'edition_languages': {'V3': 'ja', 'V4': 'fr'},
        }),
      );
      File(p.join(data.path, '原文', 'C001.json')).writeAsStringSync(
        jsonEncode({
          'blocks': [
            {
              'id': 'C001-B0001',
              'kind': 'paragraph',
              'text': 'Original sentence',
            },
          ],
        }),
      );
      for (final entry in {
        '译文/zh/V1': '早版译文',
        '译文/zh/V2': '最新中文',
        '译文/ja/V3': '日本語翻訳',
        '译文/fr/V4': 'Traduction française',
      }.entries) {
        Directory(p.join(data.path, entry.key)).createSync(recursive: true);
        File(p.join(data.path, entry.key, 'C001.json'))
            .writeAsStringSync(jsonEncode({'C001-B0001': entry.value}));
      }
      await tester.runAsync(() => controller.reloadBooks());
      await tester.pumpWidget(OpenBookApp(controller: controller));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('book_more_languages_多语测试')), findsOneWidget);
      await tester.tap(find.byKey(const Key('book_more_languages_多语测试')));
      await tester.pumpAndSettle();
      expect(find.text('原 英 · 译 中 法 日'), findsOneWidget);
      await tester.tap(find.text('关闭'));
      await tester.pumpAndSettle();

      expect(find.byKey(const Key('shelf_language_filter')), findsNothing);
      await tester.tap(find.byKey(const Key('advanced_search_toggle')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('shelf_language_filter')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('日').last);
      await tester.pumpAndSettle();
      expect(controller.selectedLanguage, 'ja');
      expect(find.byKey(const Key('book_languages_多语测试')), findsOneWidget);
      expect(tester.widget<Text>(find.byKey(const Key('book_languages_多语测试'))).data,
          '原 英 · 译 日 中');
      expect(find.byKey(const Key('book_card_山谷来信')), findsNothing);
      expect(find.byKey(const Key('book_card_多语测试')), findsOneWidget);
      await tester.enterText(find.byKey(const Key('search_input')), '山谷');
      await tester.pumpAndSettle();
      expect(controller.exactHits, isEmpty);
      await tester.tap(find.byKey(const Key('clear_search_button')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('shelf_language_filter')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('不限').last);
      await tester.pumpAndSettle();
      expect(controller.selectedLanguage, isNull);
      await tester.tap(find.byKey(const Key('advanced_search_toggle')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('book_card_多语测试')));
      await tester.pumpAndSettle();
      expect(find.text('最新中文'), findsWidgets);
      await tester.tap(find.byKey(const Key('reader_settings_button')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('edition_selector_button')));
      await tester.pumpAndSettle();
      expect(find.text('V1'), findsOneWidget);
      expect(find.text('V3'), findsNothing);
      await tester.tap(find.text('V1'));
      await tester.pumpAndSettle();
      expect(find.text('早版译文'), findsWidgets);
      await tester.tap(find.byKey(const Key('reader_settings_button')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('language_selector_button')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('日'));
      await tester.pumpAndSettle();
      expect(find.text('日本語翻訳'), findsWidgets);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'Software E-Ink Reader paginates long chapter and supports left/right tap zones and keyboard',
    (tester) async {
      tester.view.physicalSize = const Size(390, 700);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      // Create a multi-paragraph book guaranteed to span multiple pages at 390x700.
      final dataDir = Directory(p.join(storage.booksDir.path, '长章分页测试', '数据'));
      Directory(p.join(dataDir.path, '原文')).createSync(recursive: true);
      Directory(p.join(dataDir.path, '译文/zh/V1')).createSync(recursive: true);
      File(p.join(dataDir.path, '项目.json')).writeAsStringSync(
        jsonEncode(<String, dynamic>{
          'title': '长章分页测试',
          'author': '测试者',
          'edition': 'V1',
          'tags': <String>['文学'],
        }),
      );

      final blocks = <Map<String, dynamic>>[
        {
          'id': 'C001-B0001',
          'kind': 'heading',
          'level': 1,
          'text': 'Chapter One',
        },
        for (var i = 2; i <= 18; i++)
          {
            'id': 'C001-B${i.toString().padLeft(4, '0')}',
            'kind': 'paragraph',
            'text': List.filled(
              i == 2 ? 80 : 1,
              'Paragraph $i in English with enough words to occupy multiple lines on a compact mobile e-ink reader screen.',
            ).join(' '),
          },
      ];
      final v1 = <String, String>{
        'C001-B0001': '第一章 墨水屏分页测试',
        for (var i = 2; i <= 18; i++)
          'C001-B${i.toString().padLeft(4, '0')}': List.filled(
            i == 2 ? 80 : 1,
            '第 $i 段中文测试正文，用于验证软件墨水屏模式在手机竖屏视口下能够准确按高度分页并通过左右点击翻页。',
          ).join(' '),
      };
      File(p.join(dataDir.path, '原文', 'C001.json'))
          .writeAsStringSync(jsonEncode(blocks));
      File(p.join(dataDir.path, '译文/zh/V1', 'C001.json'))
          .writeAsStringSync(jsonEncode(v1));
      File(p.join(dataDir.path, '原文', 'C002.json')).writeAsStringSync(
        jsonEncode([
          {
            'id': 'C002-B0001',
            'kind': 'heading',
            'level': 1,
            'text': 'Chapter Two',
          },
          {'id': 'C002-B0002', 'kind': 'paragraph', 'text': 'Last chapter.'},
        ]),
      );
      File(p.join(dataDir.path, '译文/zh/V1', 'C002.json')).writeAsStringSync(
        jsonEncode({'C002-B0001': '第二章', 'C002-B0002': '最后一章。'}),
      );

      await controller.reloadBooks();
      await controller.toggleEinkMode();
      final longBook = controller.books.firstWhere((b) => b.title == '长章分页测试');

      await tester.pumpWidget(
        OpenBookApp(
          controller: controller,
          homeOverride: ReaderScreen(
            controller: controller,
            book: longBook,
            initialShowToolbar: false,
          ),
        ),
      );
      await tester.pumpAndSettle();

      final indicatorFinder = find.byKey(const Key('eink_page_indicator'));
      expect(indicatorFinder, findsOneWidget);
      final initialText = tester.widget<Text>(indicatorFinder).data!;
      expect(initialText, startsWith('第 1 / '));
      expect(initialText, isNot(contains('第 1 / 1 页')));

      final scrollable = find
          .descendant(
            of: find.byKey(const Key('eink_tap_area')),
            matching: find.byType(Scrollable),
          )
          .first;
      ScrollPosition position() =>
          tester.state<ScrollableState>(scrollable).position;
      final step = position().viewportDimension * .8;

      // Tap right 30% -> next overlapping viewport (page 2).
      final tapAreaRect = tester.getRect(
        find.byKey(const Key('eink_tap_area')),
      );
      await tester.tapAt(
        Offset(
          tapAreaRect.left + tapAreaRect.width * 0.85,
          tapAreaRect.center.dy,
        ),
      );
      await tester.pump();
      await tester.pumpAndSettle();
      expect(position().pixels, closeTo(step, .1));
      expect(tester.widget<Text>(indicatorFinder).data!, startsWith('第 2 / '));

      // Tap left 30% -> previous page (page 1).
      await tester.tapAt(
        Offset(
          tapAreaRect.left + tapAreaRect.width * 0.15,
          tapAreaRect.center.dy,
        ),
      );
      await tester.pump();
      await tester.pumpAndSettle();
      expect(position().pixels, closeTo(0, .1));
      expect(tester.widget<Text>(indicatorFinder).data!, startsWith('第 1 / '));

      // Several consecutive button taps must still be instantaneous, relative
      // jumps; progress writes cannot rebuild the app or snap to a page grid.
      final notificationsBefore = <int>[];
      void countNotification() => notificationsBefore.add(1);
      controller.addListener(countNotification);
      for (var i = 1; i <= 3; i++) {
        await tester.tap(find.byKey(const Key('next_page_button')));
        expect(position().pixels, closeTo(step * i, .1));
      }
      await tester.pumpAndSettle();
      expect(notificationsBefore, isEmpty);
      controller.removeListener(countNotification);
      position().jumpTo(0);
      await tester.pumpAndSettle();

      // Tap center 40% -> reveals toolbar.
      await tester.tapAt(tapAreaRect.center);
      await tester.pump();
      expect(find.byKey(const Key('reading_mode_translation')), findsNothing);
      expect(find.byKey(const Key('reader_settings_button')), findsOneWidget);
      expect(
        find.descendant(
          of: find.byKey(const Key('reader_settings_button')),
          matching: find.byIcon(Icons.settings_outlined),
        ),
        findsOneWidget,
      );

      // Keyboard ArrowRight turns page cleanly.
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
      await tester.pumpAndSettle();
      expect(position().pixels, closeTo(position().viewportDimension * .8, .1));
      expect(tester.widget<Text>(indicatorFinder).data!, startsWith('第 2 / '));

      // Optional hardware volume keys share the exact same 80% path.
      await controller.updateSettings(
        controller.settings.copyWith(volumeKeysEnabled: true),
      );
      await tester.pumpAndSettle();
      final previousOffset = position().pixels;
      await tester.sendKeyEvent(LogicalKeyboardKey.audioVolumeDown);
      await tester.pumpAndSettle();
      expect(
        position().pixels - previousOffset,
        closeTo(position().viewportDimension * .8, .1),
      );

      // Simulate the native Android method-channel event. It must reach the
      // same jump calculation as a keyboard event, with no separate animation.
      final afterKeyboard = position().pixels;
      await TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .handlePlatformMessage(
            'dev.openbook/volume_keys',
            const StandardMethodCodec().encodeMethodCall(
              const MethodCall('onVolumeKey', 'up'),
            ),
            null,
          );
      await tester.pumpAndSettle();
      expect(
        position().pixels,
        closeTo(afterKeyboard - position().viewportDimension * .8, .1),
      );

      // Partial final jump must not lose text; previous button decrements page
      // number by one even when the final remaining amount is shorter than a step.
      position().jumpTo(position().maxScrollExtent);
      await tester.pumpAndSettle();
      int currentPage() => int.parse(
        RegExp(r'第 (\d+)')
            .firstMatch(tester.widget<Text>(indicatorFinder).data!)!
            .group(1)!,
      );
      final lastPage = currentPage();
      final lastOffset = position().pixels;
      await tester.tap(find.byKey(const Key('prev_page_button')));
      await tester.pumpAndSettle();
      expect(
        position().pixels,
        closeTo(lastOffset - position().viewportDimension * .8, .1),
      );
      expect(currentPage(), lastPage - 1);
      // A full viewport at the chapter tail does not jump to the next chapter
      // until the reader deliberately requests another turn.
      await tester.tap(find.byKey(const Key('next_page_button')));
      await tester.pumpAndSettle();
      expect(position().pixels, closeTo(position().maxScrollExtent, .1));
      await tester.tap(find.byKey(const Key('next_page_button')));
      await tester.pumpAndSettle();
      expect(position().pixels, closeTo(0, .1));
      expect(tester.widget<Text>(indicatorFinder).data!, contains('第二章'));
      expect(controller.progressFor(longBook.id)!.chapterId, 'C002');
      await tester.tap(find.byKey(const Key('prev_page_button')));
      await tester.pumpAndSettle();
      expect(position().pixels, closeTo(position().maxScrollExtent, .1));
      expect(controller.progressFor(longBook.id)!.chapterId, 'C001');

      // A narrower/taller display must use the newly laid-out viewport.
      tester.view.physicalSize = const Size(430, 850);
      await tester.pumpAndSettle();
      position().jumpTo(0);
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('next_page_button')));
      await tester.pumpAndSettle();
      expect(position().pixels, closeTo(position().viewportDimension * .8, .1));
      expect(
        controller.progressFor(longBook.id)!.scrollOffset,
        closeTo(position().pixels, .1),
      );

      final expectedOffset = position().pixels;
      await tester.pumpWidget(const SizedBox.shrink());
      await tester.pumpAndSettle();
      await tester.pumpWidget(
        OpenBookApp(
          controller: controller,
          homeOverride: ReaderScreen(controller: controller, book: longBook),
        ),
      );
      await tester.pumpAndSettle();
      expect(position().pixels, closeTo(expectedOffset, .1));

      // Leaving e-ink restores ordinary scroll; a volume key cannot intercept
      // audio or page-turn outside the e-ink reader.
      await controller.toggleEinkMode();
      await tester.pumpAndSettle();
      final normalScroll = find
          .descendant(
            of: find.byType(ReaderScreen),
            matching: find.byType(Scrollable),
          )
          .first;
      final normalPosition = tester
          .state<ScrollableState>(normalScroll)
          .position;
      expect(normalPosition.pixels, closeTo(expectedOffset, .1));
      await tester.sendKeyEvent(LogicalKeyboardKey.audioVolumeDown);
      await tester.pumpAndSettle();
      expect(normalPosition.pixels, closeTo(expectedOffset, .1));
      await tester.drag(normalScroll, const Offset(0, -175));
      await tester.pumpAndSettle();
      expect(normalPosition.pixels, greaterThan(expectedOffset));
      final moved = normalPosition.pixels;
      await controller.toggleEinkMode();
      await tester.pumpAndSettle();
      expect(position().pixels, closeTo(moved, .1));
    },
  );

  testWidgets(
    'Public library has fixed GitHub entry and collapsed custom configuration',
    (tester) async {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      await tester.pumpWidget(
        OpenBookApp(
          controller: controller,
          homeOverride: GitSyncScreen(
            controller: controller,
            catalogService: _EmptyCatalogService(),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('公共书库'), findsOneWidget);
      expect(find.text('OpenBook 公开示例书库'), findsOneWidget);
      expect(find.byKey(const Key('sync_now_button')), findsNothing);
      expect(find.byKey(const Key('git_repo_url_input')), findsNothing);
      await tester.tap(find.byKey(const Key('public_shelf_more')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('sync_now_button')), findsOneWidget);
      expect(
        find.byKey(const Key('delete_repo_default-openbook-public-library')),
        findsNothing,
      );
      await tester.tap(find.byKey(const Key('source_settings_toggle')));
      await tester.pumpAndSettle();
      expect(find.text('暂无自定义来源'), findsOneWidget);
      expect(
        find.byKey(const Key('delete_repo_default-openbook-public-library')),
        findsNothing,
      );
      expect(controller.books, isNotEmpty);
    },
  );
}

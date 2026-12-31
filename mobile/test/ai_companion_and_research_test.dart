import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:openbook_mobile/app.dart';
import 'package:openbook_mobile/data/local_storage.dart';
import 'package:openbook_mobile/models/ai_config.dart';
import 'package:openbook_mobile/models/book_models.dart';
import 'package:openbook_mobile/models/reader_models.dart';
import 'package:openbook_mobile/screens/ai_companion_screen.dart';
import 'package:openbook_mobile/screens/reader_screen.dart';
import 'package:openbook_mobile/services/ai_companion_service.dart';
import 'package:openbook_mobile/services/deep_research_service.dart';
import 'package:openbook_mobile/services/document_service.dart';
import 'package:openbook_mobile/services/safe_http.dart';
import 'package:openbook_mobile/state/app_controller.dart';
import 'package:openbook_mobile/theme/app_theme.dart';
import 'package:path/path.dart' as p;
import 'package:shared_preferences/shared_preferences.dart';

Future<void> _seedBook(
  Directory booksDir, {
  required String folder,
  required String title,
  required String author,
  required List<String> tags,
  required Map<String, List<Map<String, dynamic>>> chaptersSource,
  required Map<String, Map<String, String>> chaptersV1,
}) async {
  final dataDir = Directory(p.join(booksDir.path, folder, '数据'));
  Directory(p.join(dataDir.path, '原文')).createSync(recursive: true);
  Directory(p.join(dataDir.path, '译文/zh/V1')).createSync(recursive: true);
  File(p.join(dataDir.path, '项目.json')).writeAsStringSync(
    jsonEncode(<String, dynamic>{
      'title': title,
      'author': author,
      'edition': 'V1',
      'start': chaptersSource.keys.first,
      'tags': tags,
    }),
  );
  for (final entry in chaptersSource.entries) {
    File(p.join(dataDir.path, '原文', '${entry.key}.json'))
        .writeAsStringSync(jsonEncode(entry.value));
  }
  for (final entry in chaptersV1.entries) {
    File(p.join(dataDir.path, '译文/zh/V1', '${entry.key}.json'))
        .writeAsStringSync(jsonEncode(entry.value));
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late Directory tempRoot;
  late Directory exportDir;
  late LocalStorage storage;
  late AppController controller;

  setUp(() async {
    SharedPreferences.setMockInitialValues(<String, Object>{});
    tempRoot = await Directory.systemTemp.createTemp('openbook_ai_test_');
    exportDir = Directory(p.join(tempRoot.path, 'exports'))..createSync();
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

  test('Dark Warm Charcoal editorial theme coexists cleanly with Warm Paper and Software E-Ink', () {
    final dark = OpenBookTheme.build(
      einkMode: false,
      brightness: Brightness.dark,
    );
    expect(dark.scaffoldBackgroundColor, const Color(0xFF1C1B18));
    expect(dark.colorScheme.onSurface, const Color(0xFFEAE6DC));

    final light = OpenBookTheme.build(
      einkMode: false,
      brightness: Brightness.light,
    );
    expect(light.scaffoldBackgroundColor, const Color(0xFFF9F7F2));

    final eink = OpenBookTheme.build(
      einkMode: true,
      brightness: Brightness.dark,
    );
    expect(eink.scaffoldBackgroundColor, const Color(0xFFFFFFFF));
    expect(eink.colorScheme.onSurface, const Color(0xFF000000));
  });

  test(
    'new readers default to translation; saved bilingual mode is respected',
    () {
      expect(const AppSettings().readingMode, ReadingMode.translation);
      expect(AppSettings.fromJson({}).readingMode, ReadingMode.translation);
      expect(
        AppSettings.fromJson({'readingMode': 'bilingual'}).readingMode,
        ReadingMode.bilingual,
      );
    },
  );

  test('all context options are independent, persistent, and sent only when checked', () async {
    const block = TextBlock(
      id: 'C001-B0004',
      kind: BlockKind.paragraph,
      sourceText: 'ORIGINAL_FULL prefix SNIPPET suffix',
      translatedText: 'TRANSLATED_FULL',
    );
    const config = AiConfig(
      enabled: true,
      baseUrl: 'https://example.com/v1',
      model: 'mock',
      apiKey: 'test-secret',
    );
    const storage = AiConfigStorage();
    for (var bits = 0; bits < 8; bits++) {
      final selected = (bits & 1) != 0;
      final paragraph = (bits & 2) != 0;
      final reference = (bits & 4) != 0;
      final chosen = config.copyWith(
        includeSelectedText: selected,
        includeCurrentParagraph: paragraph,
        includeReferenceParagraph: reference,
      );
      await storage.save(chosen);
      final saved = await storage.load();
      expect(saved.apiKey, isEmpty);
      expect(saved.includeSelectedText, selected);
      expect(saved.includeCurrentParagraph, paragraph);
      expect(saved.includeReferenceParagraph, reference);

      for (final original in [false, true]) {
        final api = MockClient((req) async {
          final body = jsonDecode(req.body) as Map<String, dynamic>;
          final prompt = (body['messages'] as List).first['content'] as String;
          expect(prompt.contains('选中文字'), selected);
          expect(prompt.contains('所在整段'), paragraph);
          expect(prompt.contains('对应参照段'), reference);
          expect(
            prompt.contains('ORIGINAL_FULL'),
            original ? paragraph : reference,
          );
          expect(
            prompt.contains('TRANSLATED_FULL'),
            original ? reference : paragraph,
          );
          return http.Response(
            jsonEncode({
              'choices': [
                {
                  'message': {'content': 'OK'},
                },
              ],
            }),
            200,
          );
        });
        final response = await const AiCompanionService().sendMessage(
          config: chosen,
          history: const [],
          userText: 'explain',
          books: const [],
          selectedBlock: block,
          selectedText: 'SNIPPET',
          selectedOriginal: original,
          client: api,
        );
        expect(response.content, 'OK');
      }
    }
  });

  test('missing translation omits reference and oversize context never calls provider', () async {
    const config = AiConfig(enabled: true, apiKey: 'mock');
    const untranslated = TextBlock(
      id: 'C001-B0002',
      kind: BlockKind.paragraph,
      sourceText: 'ORIGINAL_ONLY',
    );
    final entries = AiCompanionService.readerContextEntries(
      config: config,
      block: untranslated,
      selectedText: 'ONLY',
      selectedOriginal: false,
    );
    expect(entries['所在整段（原文）'], 'ORIGINAL_ONLY');
    expect(entries.containsKey('对应参照段（译文）'), isFalse);
    final big = TextBlock(
      id: 'C001-B0003',
      kind: BlockKind.paragraph,
      sourceText: 'x' * 16001,
    );
    var calls = 0;
    final client = MockClient((request) async {
      calls++;
      return http.Response('{}', 500);
    });
    await expectLater(
      const AiCompanionService().sendMessage(
        config: config,
        history: const [],
        userText: 'explain',
        books: const [],
        selectedBlock: big,
        client: client,
      ),
      throwsA(isA<AiServiceException>()),
    );
    expect(calls, 0);
  });

  testWidgets('AI settings switches immediately persist without an API key', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(390, 760);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      OpenBookApp(
        controller: controller,
        homeOverride: AiCompanionScreen(
          controller: controller,
          initialTabIndex: 2,
        ),
      ),
    );
    await tester.pumpAndSettle();
    for (final name in ['selection', 'paragraph', 'reference']) {
      final finder = find.byKey(Key('ai_context_$name'));
      expect(tester.widget<CheckboxListTile>(finder).value, isTrue);
      await tester.tap(finder);
      await tester.pumpAndSettle();
      expect(tester.widget<CheckboxListTile>(finder).value, isFalse);
    }
    final saved = await const AiConfigStorage().load();
    expect(saved.includeSelectedText, isFalse);
    expect(saved.includeCurrentParagraph, isFalse);
    expect(saved.includeReferenceParagraph, isFalse);
  });

  test('does not persist secret keys and rejects unsafe endpoints', () async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(
      'openbook_mobile_byok_ai_config_v1',
      jsonEncode({
        'apiKey': 'old-secret',
        'externalSearchApiKey': 'old-search',
        'baseUrl': 'https://example.com/v1',
        'model': 'model',
      }),
    );
    const storage = AiConfigStorage();
    final loaded = await storage.load();
    expect(loaded.apiKey, isEmpty);
    expect(loaded.enabled, isFalse);
    expect(
      prefs.getString('openbook_mobile_byok_ai_config_v1'),
      isNot(contains('old-secret')),
    );
    expect(
      prefs.getString('openbook_mobile_byok_ai_config_v1'),
      isNot(contains('old-search')),
    );
    for (final url in [
      'http://example.com/v1',
      'https://user:secret@example.com',
      'https://example.com?secret=x',
      'https://example.com#fragment',
      'file:///tmp/key',
    ]) {
      final config = AiConfig(baseUrl: url, model: 'model', apiKey: 'key');
      expect(config.isModelConfigured, isFalse);
      expect(() => config.normalizedChatEndpoint, throwsFormatException);
    }
    await controller.setAiEnabled(true);
    expect(controller.aiConfig.enabled, isTrue);
    await controller.updateAiConfig(
      controller.aiConfig.copyWith(apiKey: 'session-key'),
    );
    expect(controller.aiConfig.apiKey, 'session-key');
    expect((await storage.load()).apiKey, isEmpty);
    await controller.setAiEnabled(false);
    expect(controller.aiConfig.apiKey, isEmpty);
    expect((await storage.load()).enabled, isFalse);
  });

  test('credential-bearing requests disable redirects', () async {
    http.BaseRequest? request;
    final client = _CaptureClient((value) {
      request = value;
      return http.StreamedResponse(
        Stream<List<int>>.value([]),
        307,
        headers: {'location': 'https://other.example/redirect'},
      );
    });
    final response = await sendNoRedirect(
      client,
      'POST',
      Uri.parse('https://model.example/v1/chat/completions'),
      headers: {'Authorization': 'Bearer test-key'},
      body: '{}',
    );
    expect(response.statusCode, 307);
    expect(request!.followRedirects, isFalse);
    expect(request!.url.host, 'model.example');
    await expectLater(
      sendNoRedirect(
        client,
        'GET',
        Uri.parse('http://model.example'),
        headers: {},
      ),
      throwsFormatException,
    );
  });

  testWidgets('AI entry is absent by default; only enabled in settings', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(390, 760);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(OpenBookApp(controller: controller));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('shelf_ai_button')), findsNothing);
    await tester.tap(find.byKey(const Key('shelf_reading_settings_button')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('shelf_ai_switch')), findsOneWidget);
    await tester.tap(find.byKey(const Key('shelf_ai_switch')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('shelf_ai_button')), findsOneWidget);
    await tester.tap(find.text('完成'));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('shelf_ai_button')), findsNothing);
    await tester.tap(find.byKey(const Key('shelf_reading_settings_button')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('shelf_ai_switch')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('完成'));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('shelf_ai_button')), findsNothing);
  });

  testWidgets(
    'mobile keeps the real scrollable reader above AI through reflow, selection, navigation and folding',
    (tester) async {
      tester.view.physicalSize = const Size(390, 780);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      final source = <String, List<Map<String, dynamic>>>{};
      final translations = <String, Map<String, String>>{};
      for (final ch in ['C001', 'C002']) {
        source[ch] = [
          {
            'id': '$ch-B0001',
            'kind': 'heading',
            'level': 1,
            'text': 'Chapter $ch',
          },
          for (var i = 2; i <= 25; i++)
            {
              'id': '$ch-B${i.toString().padLeft(4, '0')}',
              'kind': 'paragraph',
              'text': 'Source paragraph $ch $i. ' * 5,
            },
        ];
        translations[ch] = {
          '$ch-B0001': '章节 $ch',
          for (var i = 2; i <= 25; i++)
            '$ch-B${i.toString().padLeft(4, '0')}': '正文段落 $ch $i。' * 8,
        };
      }
      await tester.runAsync(() async {
        await _seedBook(
          storage.booksDir,
          folder: 'split-real-reader',
          title: '正文验证',
          author: '测试',
          tags: ['文学'],
          chaptersSource: source,
          chaptersV1: translations,
        );
        await controller.reloadBooks();
      });
      final book = controller.books.firstWhere(
        (b) => b.id == 'split-real-reader',
      );
      await tester.pumpWidget(
        OpenBookApp(
          controller: controller,
          homeOverride: ReaderScreen(controller: controller, book: book),
        ),
      );
      await tester.pumpAndSettle();
      final root = find.byKey(const Key('reader_main_body'));
      final scroll = find
          .descendant(of: root, matching: find.byType(Scrollable))
          .first;
      ScrollPosition position() =>
          tester.state<ScrollableState>(scroll).position;
      Finder marker(String id) => find.byKey(Key('reader_block_$id'));
      final input = find.byKey(const Key('ai_chat_input'));
      final split = find.byKey(const Key('reader_mobile_split'));
      final embedded = find.byKey(const Key('reader_embedded_ai'));
      expect(find.byKey(const Key('reader_ai_button')), findsNothing);
      expect(embedded, findsNothing);
      final originalScroll = position();
      await tester.ensureVisible(marker('C001-B0009'));
      await tester.pumpAndSettle();
      final beforeOpen = position().pixels;
      expect(beforeOpen, greaterThan(0));

      await controller.setAiEnabled(true);
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('reader_ai_button')));
      await tester.pumpAndSettle();
      expect(position(), same(originalScroll));
      expect(position().pixels, closeTo(beforeOpen, .1));
      expect(
        tester.getRect(scroll).bottom,
        lessThan(tester.getRect(input).top),
      );
      expect(find.byKey(const Key('reader_reference_body')), findsNothing);
      expect(input, findsOneWidget);
      final oldHeight = tester.getSize(scroll).height;
      await tester.drag(split, const Offset(0, -42));
      await tester.pumpAndSettle();
      expect(tester.getSize(scroll).height, lessThan(oldHeight));
      expect(position().pixels, closeTo(beforeOpen, .1));
      await tester.enterText(input, '保留我的聊天草稿');

      // Identify the first still-visible actual paragraph, then exercise selection.
      await tester.ensureVisible(marker('C001-B0009'));
      await tester.pumpAndSettle();
      final selected = find.byKey(
        const Key('reader_select_C001-B0009_translation'),
      );
      await tester.longPress(selected);
      await tester.pumpAndSettle();
      expect(
        tester.widget<AiCompanionScreen>(embedded).initialSelectedBlock?.id,
        'C001-B0009',
      );
      expect(
        tester.widget<AiCompanionScreen>(embedded).initialSelectedText,
        isNotEmpty,
      );
      // Exact selection events retain the chosen portion, without requiring the ask action.
      final selectable = tester.widget<SelectableText>(selected);
      selectable.onSelectionChanged!(
        const TextSelection(baseOffset: 0, extentOffset: 4),
        SelectionChangedCause.longPress,
      );
      await tester.pumpAndSettle();
      expect(
        tester.widget<AiCompanionScreen>(embedded).initialSelectedText,
        '正文段落',
      );
      await tester.tap(input);
      await tester.pumpAndSettle();
      expect(
        tester.widget<AiCompanionScreen>(embedded).initialSelectedText,
        '正文段落',
      );
      expect(
        tester.widget<AiCompanionScreen>(embedded).initialSelectedBlock?.id,
        'C001-B0009',
      );
      expect(tester.widget<TextField>(input).controller!.text, '保留我的聊天草稿');
      final excerpt = find.byKey(const Key('ai_context_excerpt'));
      expect(tester.widget<Text>(excerpt).data, '正文段落');
      expect(tester.widget<Text>(excerpt).maxLines, 1);
      await controller.updateAiConfig(
        controller.aiConfig.copyWith(includeSelectedText: false),
      );
      await tester.pumpAndSettle();
      expect(excerpt, findsNothing);
      await controller.updateAiConfig(
        controller.aiConfig.copyWith(includeSelectedText: true),
      );
      await tester.pumpAndSettle();
      expect(tester.widget<Text>(excerpt).data, '正文段落');
      expect(find.byKey(const Key('reader_reference_body')), findsNothing);

      // Explicit reference is temporary and does not replace the underlying reader or chat.
      await tester.longPress(marker('C001-B0009'));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('block_reference_action')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('reader_reference_body')), findsOneWidget);
      expect(find.text('C001-B0009'), findsWidgets);
      await tester.tap(find.byTooltip('关闭参照区'));
      await tester.pumpAndSettle();
      expect(input, findsOneWidget);
      expect(position(), same(originalScroll));

      // True bilingual reading stays above chat; reflow keeps the visible paragraph nearby.
      await tester.tap(find.byKey(const Key('reader_settings_button')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('reading_mode_bilingual')));
      await tester.pumpAndSettle();
      final slider = find.byType(Slider).first;
      final sliderRect = tester.getRect(slider);
      await tester.tapAt(Offset(sliderRect.right - 20, sliderRect.center.dy));
      await tester.pumpAndSettle();
      expect(controller.settings.fontSize, greaterThan(18));
      Navigator.of(tester.element(find.text('阅读设置'))).pop();
      await tester.pumpAndSettle();
      expect(controller.settings.readingMode, ReadingMode.bilingual);
      expect(input, findsOneWidget);
      expect(
        find.text(('Source paragraph C001 9. ' * 5).trim()),
        findsOneWidget,
      );
      expect(find.text('正文段落 C001 9。' * 8), findsOneWidget);
      expect(
        tester.getRect(marker('C001-B0009')).overlaps(tester.getRect(scroll)),
        isTrue,
      );
      expect(position(), same(originalScroll));

      // The same reader handles章 switching while the chat remains open.
      await tester.tap(find.byKey(const Key('reader_toc_button')));
      await tester.pumpAndSettle();
      final ch2 = find.descendant(
        of: find.byType(Drawer),
        matching: find.text('章节 C002'),
      );
      await tester.tap(ch2);
      await tester.pumpAndSettle();
      expect(
        tester.widget<AiCompanionScreen>(embedded).currentChapterId,
        'C002',
      );
      expect(
        tester.widget<AiCompanionScreen>(embedded).initialSelectedBlock,
        isNull,
      );
      expect(input, findsOneWidget);
      tester.widget<AiCompanionScreen>(embedded).onCitationJump!(
        CitationJumpTarget(
          bookId: book.id,
          chapterId: 'C001',
          blockId: 'C001-B0017',
        ),
      );
      await tester.pumpAndSettle();
      expect(
        tester.widget<AiCompanionScreen>(embedded).currentChapterId,
        'C001',
      );
      expect(input, findsOneWidget);
      expect(
        tester.getRect(marker('C001-B0017')).overlaps(tester.getRect(scroll)),
        isTrue,
      );

      // Taller keyboard still leaves real reading and the chat composer on-screen.
      tester.view.viewInsets = const FakeViewPadding(bottom: 340);
      await tester.pumpAndSettle();
      expect(input, findsOneWidget);
      expect(tester.getSize(scroll).height, greaterThan(0));
      expect(tester.takeException(), isNull);
      tester.view.resetViewInsets();
      await tester.pumpAndSettle();

      // Desktop remains side-by-side reader and AI-above-reference right column.
      tester.view.physicalSize = const Size(1280, 800);
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('reader_reference_fold')));
      await tester.pumpAndSettle();
      expect(
        tester.getTopLeft(find.byKey(const Key('reader_ai_host'))).dy,
        lessThan(
          tester.getTopLeft(find.byKey(const Key('reader_reference_body'))).dy,
        ),
      );
      expect(tester.widget<TextField>(input).controller!.text, '保留我的聊天草稿');
      tester.view.physicalSize = const Size(390, 780);
      await tester.pumpAndSettle();
      final originalSelection = tester.widget<SelectableText>(
        find.byKey(const Key('reader_select_C001-B0017_original')),
      );
      originalSelection.onSelectionChanged!(
        const TextSelection(baseOffset: 0, extentOffset: 6),
        SelectionChangedCause.longPress,
      );
      await tester.pumpAndSettle();
      expect(
        tester.widget<AiCompanionScreen>(embedded).initialSelectedText,
        'Source',
      );
      expect(
        tester.widget<AiCompanionScreen>(embedded).initialSelectedOriginal,
        isTrue,
      );
      final beforeClose = position().pixels;
      await tester.tap(find.byKey(const Key('reader_ai_fold')));
      await tester.pumpAndSettle();
      expect(input, findsNothing);
      expect(position(), same(originalScroll));
      expect(position().pixels, closeTo(beforeClose, .1));
      expect(
        tester.getRect(marker('C001-B0017')).overlaps(tester.getRect(scroll)),
        isTrue,
      );
      expect(tester.takeException(), isNull);
      await tester.tap(find.byKey(const Key('reader_ai_button')));
      await tester.pumpAndSettle();
      expect(tester.widget<TextField>(input).controller!.text, '保留我的聊天草稿');
      expect(
        tester.widget<AiCompanionScreen>(embedded).initialSelectedBlock,
        isNull,
      );
      expect(
        tester.widget<AiCompanionScreen>(embedded).initialSelectedText,
        isEmpty,
      );

      // Ask about a lower paragraph from full-screen reading: split must reveal it
      // if it would otherwise be concealed by chat, not replace the whole page.
      await tester.tap(find.byKey(const Key('reader_ai_fold')));
      await tester.pumpAndSettle();
      await controller.updateSettings(
        controller.settings.copyWith(
          readingMode: ReadingMode.translation,
          fontSize: 18,
        ),
      );
      await tester.pumpAndSettle();
      final lower = marker('C001-B0020');
      await Scrollable.ensureVisible(tester.element(lower), alignment: 1);
      await tester.pumpAndSettle();
      await tester.longPress(lower);
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('block_ask_ai_action')));
      await tester.pumpAndSettle();
      expect(input, findsOneWidget);
      expect(
        tester.widget<AiCompanionScreen>(embedded).initialSelectedBlock?.id,
        'C001-B0020',
      );
      expect(tester.getRect(lower).overlaps(tester.getRect(scroll)), isTrue);
      expect(position(), same(originalScroll));

      // Existing advanced settings remain persistent.
      await tester.tap(find.byKey(const Key('reader_settings_button')));
      await tester.pumpAndSettle();
      expect(controller.settings.advancedReadingOpen, isFalse);
      await tester.tap(find.text('高级设置'));
      await tester.pumpAndSettle();
      expect(controller.settings.advancedReadingOpen, isTrue);
      expect(
        (await tester.runAsync(storage.loadSettings))!.advancedReadingOpen,
        isTrue,
      );
      Navigator.of(tester.element(find.text('阅读设置'))).pop();
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('reader_settings_button')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('reader_ai_switch')), findsOneWidget);
      await tester.tap(find.text('高级设置'));
      await tester.pumpAndSettle();
      expect(controller.settings.advancedReadingOpen, isFalse);
    },
  );

  test('persists BYOK AiConfig in SharedPreferences and builds vendor-native web search parameters', () async {
    const cfg = AiConfig(
      providerPreset: AiProviderPreset.qwen,
      baseUrl: 'https://dashscope.aliyuncs.com/compatible-mode/v1',
      model: 'qwen-plus',
      apiKey: 'sk-test-local-only',
      nativeWebSearchMode: NativeWebSearchMode.qwen,
      externalSearchProvider: ExternalSearchProvider.tavily,
      externalSearchApiKey: 'tvly-test',
    );
    const cfgStorage = AiConfigStorage();
    await cfgStorage.save(cfg);
    final loaded = await cfgStorage.load();
    expect(loaded.baseUrl, cfg.baseUrl);
    expect(loaded.model, 'qwen-plus');
    expect(loaded.apiKey, isEmpty);
    expect(loaded.externalSearchApiKey, isEmpty);
    final raw = (await SharedPreferences.getInstance()).getString(
      'openbook_mobile_byok_ai_config_v1',
    );
    expect(raw, isNot(contains('sk-test-local-only')));
    expect(raw, isNot(contains('tvly-test')));
    expect(loaded.nativeWebSearchMode, NativeWebSearchMode.qwen);
    expect(loaded.isExternalSearchEnabled, isFalse);
    expect(loaded.enabled, isFalse);

    final qwenPayload = cfg.applyNativeWebSearch(<String, dynamic>{
      'model': 'qwen-plus',
      'messages': const <dynamic>[],
    }, enableWebSearch: true);
    expect(qwenPayload['enable_search'], isTrue);

    final kimiPayload = cfg
        .copyWith(nativeWebSearchMode: NativeWebSearchMode.kimi)
        .applyNativeWebSearch(<String, dynamic>{
          'model': 'moonshot-v1-auto',
          'tools': <dynamic>[],
        }, enableWebSearch: true);
    final kimiTools = kimiPayload['tools'] as List;
    expect(
      kimiTools.any(
        (t) =>
            t is Map &&
            t['type'] == 'builtin_function' &&
            (t['function'] as Map)['name'] == r'$web_search',
      ),
      isTrue,
    );

    final orPayload = cfg
        .copyWith(
          model: 'openai/gpt-4o-mini',
          nativeWebSearchMode: NativeWebSearchMode.openrouter,
        )
        .applyNativeWebSearch(<String, dynamic>{
          'model': 'openai/gpt-4o-mini',
        }, enableWebSearch: true);
    expect(orPayload['model'], 'openai/gpt-4o-mini:online');

    final zhipuPayload = cfg
        .copyWith(nativeWebSearchMode: NativeWebSearchMode.zhipu)
        .applyNativeWebSearch(<String, dynamic>{
          'model': 'glm-4-plus',
          'tools': <dynamic>[],
        }, enableWebSearch: true);
    expect(
      (zhipuPayload['tools'] as List).any(
        (t) => t is Map && t['type'] == 'web_search',
      ),
      isTrue,
    );

    final customPayload = cfg
        .copyWith(
          nativeWebSearchMode: NativeWebSearchMode.customJson,
          customNativeSearchJson: '{"search_mode": "deep"}',
        )
        .applyNativeWebSearch(<String, dynamic>{
          'model': 'custom-model',
        }, enableWebSearch: true);
    expect(customPayload['search_mode'], 'deep');
  });

  test('only injects web_search when external Search API Key is configured and supports Tavily/Brave/Serper', () async {
    const aiService = AiCompanionService();

    const noKeyCfg = AiConfig(
      apiKey: 'sk-model',
      externalSearchProvider: ExternalSearchProvider.tavily,
      externalSearchApiKey: '',
    );
    final toolsWithoutKey = aiService.buildToolDefinitions(
      config: noKeyCfg,
      allowWebSearch: true,
    );
    expect(
      toolsWithoutKey.any(
        (t) => (t['function'] as Map)['name'] == 'web_search',
      ),
      isFalse,
    );
    await expectLater(
      aiService.runExternalWebSearch(config: noKeyCfg, query: 'OpenBook'),
      throwsA(isA<AiServiceException>()),
    );

    final tavilyClient = MockClient((req) async {
      expect(req.url.host, 'api.tavily.com');
      final body = jsonDecode(req.body) as Map<String, dynamic>;
      expect(body['api_key'], 'tvly-123');
      return http.Response(
        jsonEncode(<String, dynamic>{
          'results': <Map<String, String>>[
            {
              'title': 'Tavily Hit',
              'url': 'https://example.org/t',
              'content': 'Excerpt T',
            },
          ],
        }),
        200,
      );
    });
    final tavilyCfg = noKeyCfg.copyWith(externalSearchApiKey: 'tvly-123');
    expect(
      aiService
          .buildToolDefinitions(config: tavilyCfg, allowWebSearch: true)
          .any((t) => (t['function'] as Map)['name'] == 'web_search'),
      isTrue,
    );
    final tHits = await aiService.runExternalWebSearch(
      config: tavilyCfg,
      query: 'OpenBook',
      client: tavilyClient,
    );
    expect(tHits.first['title'], 'Tavily Hit');

    final braveClient = MockClient((req) async {
      expect(req.url.host, 'api.search.brave.com');
      expect(req.headers['X-Subscription-Token'], 'brv-456');
      return http.Response(
        jsonEncode(<String, dynamic>{
          'web': <String, dynamic>{
            'results': <Map<String, String>>[
              {
                'title': 'Brave Hit',
                'url': 'https://example.org/b',
                'description': 'Excerpt B',
              },
            ],
          },
        }),
        200,
      );
    });
    final bHits = await aiService.runExternalWebSearch(
      config: tavilyCfg.copyWith(
        externalSearchProvider: ExternalSearchProvider.brave,
        externalSearchApiKey: 'brv-456',
      ),
      query: 'OpenBook',
      client: braveClient,
    );
    expect(bHits.first['title'], 'Brave Hit');

    final serperClient = MockClient((req) async {
      expect(req.url.host, 'google.serper.dev');
      expect(req.headers['X-API-KEY'], 'srp-789');
      return http.Response(
        jsonEncode(<String, dynamic>{
          'organic': <Map<String, String>>[
            {
              'title': 'Serper Hit',
              'link': 'https://example.org/s',
              'snippet': 'Excerpt S',
            },
          ],
        }),
        200,
      );
    });
    final sHits = await aiService.runExternalWebSearch(
      config: tavilyCfg.copyWith(
        externalSearchProvider: ExternalSearchProvider.serper,
        externalSearchApiKey: 'srp-789',
      ),
      query: 'OpenBook',
      client: serperClient,
    );
    expect(sHits.first['title'], 'Serper Hit');
  });

  test('executes multi-round tool calls and parses both block-ID and [book · chapter · 第N段] citations', () async {
    final docService = DocumentService(exportDirOverride: exportDir);
    final aiService = AiCompanionService(documentService: docService);
    const config = AiConfig(
      baseUrl: 'https://api.deepseek.com/v1',
      model: 'deepseek-chat',
      apiKey: 'sk-mock',
    );

    var round = 0;
    final mockClient = MockClient((request) async {
      round++;
      final reqBody = jsonDecode(request.body) as Map<String, dynamic>;
      if (round == 1) {
        final tools = reqBody['tools'] as List;
        expect(
          tools.any((t) => (t['function'] as Map)['name'] == 'web_search'),
          isFalse,
        );
        return http.Response(
          jsonEncode(<String, dynamic>{
            'choices': <Map<String, dynamic>>[
              {
                'message': <String, dynamic>{
                  'role': 'assistant',
                  'content': '',
                  'tool_calls': <Map<String, dynamic>>[
                    {
                      'id': 'call_1',
                      'type': 'function',
                      'function': <String, dynamic>{
                        'name': 'search_book',
                        'arguments': jsonEncode(<String, dynamic>{
                          'query': 'piano',
                          'scope': 'current',
                        }),
                      },
                    },
                    {
                      'id': 'call_2',
                      'type': 'function',
                      'function': <String, dynamic>{
                        'name': 'read_passage',
                        'arguments': jsonEncode(<String, dynamic>{
                          'book_id': '山谷来信',
                          'chapter_id': 'C001',
                          'block_id': 'C001-B0004',
                        }),
                      },
                    },
                    {
                      'id': 'call_3',
                      'type': 'function',
                      'function': <String, dynamic>{
                        'name': 'create_file',
                        'arguments': jsonEncode(<String, dynamic>{
                          'filename': '山谷来信摘录',
                          'format': 'docx',
                          'title': '山谷来信 · 钢琴意象笔记',
                          'markdown_content':
                              '## 钢琴声\n楼下有人弹琴 [山谷来信 · C001-B0004]。',
                        }),
                      },
                    },
                  ],
                },
              },
            ],
          }),
          200,
          headers: const <String, String>{
            'content-type': 'application/json; charset=utf-8',
          },
        );
      }

      final msgs = reqBody['messages'] as List;
      expect(
        msgs.any((m) => m['role'] == 'tool' && m['name'] == 'search_book'),
        isTrue,
      );
      expect(
        msgs.any((m) => m['role'] == 'tool' && m['name'] == 'read_passage'),
        isTrue,
      );
      expect(
        msgs.any((m) => m['role'] == 'tool' && m['name'] == 'create_file'),
        isTrue,
      );

      return http.Response(
        jsonEncode(<String, dynamic>{
          'choices': <Map<String, dynamic>>[
            {
              'message': <String, dynamic>{
                'role': 'assistant',
                'content': '书中楼下反复响起的四个钢琴音符烘托了冬夜旅店的寂静 [山谷来信 · C001-B0004]，亦可对照开篇描写 [山谷来信 · C001 · 第2段]。',
              },
            },
          ],
        }),
        200,
        headers: const <String, String>{
          'content-type': 'application/json; charset=utf-8',
        },
      );
    });

    final reply = await aiService.sendMessage(
      config: config,
      history: const <AiChatMessage>[],
      userText: '分析文中的钢琴意象，并帮我导出 Word 笔记',
      books: controller.books,
      currentBook: controller.books.first,
      currentChapterId: 'C001',
      client: mockClient,
    );

    expect(round, 2);
    expect(reply.toolTraces.length, 3);
    expect(reply.exportedFiles.length, 1);
    expect(File(reply.exportedFiles.first.filePath).existsSync(), isTrue);
    expect(reply.citations.length, 2);
    expect(reply.citations[0].bookId, '山谷来信');
    expect(reply.citations[0].chapterId, 'C001');
    expect(reply.citations[0].blockId, 'C001-B0004');
    expect(reply.citations[1].bookId, '山谷来信');
    expect(reply.citations[1].chapterId, 'C001');
    expect(reply.citations[1].blockId, 'C001-B0002');
  });

  test('executes 4-stage NotebookLM Deep Research across multiple books + docx attachment and exports report', () async {
    await _seedBook(
      storage.booksDir,
      folder: '精神现象学',
      title: '精神现象学',
      author: 'G. W. F. 黑格尔',
      tags: <String>['哲学'],
      chaptersSource: <String, List<Map<String, dynamic>>>{
        'C001': <Map<String, dynamic>>[
          {
            'id': 'C001-B0001',
            'kind': 'heading',
            'level': 1,
            'text': 'Preface',
          },
          {
            'id': 'C001-B0002',
            'kind': 'paragraph',
            'text': 'Dialectics reveals the movement of consciousness.',
          },
        ],
      },
      chaptersV1: <String, Map<String, String>>{
        'C001': <String, String>{
          'C001-B0001': '序言',
          'C001-B0002': '辩证法揭示了意识自身展开的运动。',
        },
      },
    );
    await controller.reloadBooks();

    final docService = DocumentService(exportDirOverride: exportDir);
    final docxBytes = docService.buildDocxBytes(
      title: '课堂讲义',
      markdownContent: '现代哲学中意识运动与个人体验的张力。',
    );
    final att = await docService.extractDocumentFromBytes(
      fileName: 'lecture.docx',
      bytes: docxBytes,
    );

    const researchService = DeepResearchService();
    const config = AiConfig(
      baseUrl: 'https://api.deepseek.com/v1',
      model: 'deepseek-chat',
      apiKey: 'sk-research-mock',
    );

    var llmStep = 0;
    final mockClient = MockClient((req) async {
      llmStep++;
      if (llmStep == 1) {
        return http.Response(
          jsonEncode(<String, dynamic>{
            'choices': <Map<String, dynamic>>[
              {
                'message': <String, dynamic>{
                  'content': jsonEncode(<String, dynamic>{
                    'sub_questions': <String>[
                      '意识运动如何在《精神现象学》中展开？',
                      '《山谷来信》中的寂静氛围如何映照个体体验？',
                    ],
                    'keywords': <String>['辩证法', '山谷', 'piano'],
                  }),
                },
              },
            ],
          }),
          200,
          headers: const <String, String>{
            'content-type': 'application/json; charset=utf-8',
          },
        );
      }
      if (llmStep == 2) {
        return http.Response(
          jsonEncode(<String, dynamic>{
            'choices': <Map<String, dynamic>>[
              {
                'message': <String, dynamic>{
                  'content': jsonEncode(<String, dynamic>{
                    'follow_up_queries': <String>['旅店'],
                  }),
                },
              },
            ],
          }),
          200,
          headers: const <String, String>{
            'content-type': 'application/json; charset=utf-8',
          },
        );
      }
      return http.Response(
        jsonEncode(<String, dynamic>{
          'choices': <Map<String, dynamic>>[
            {
              'message': <String, dynamic>{
                'content': '''# 跨文本主体经验深度研究报告

## 核心摘要
综合两部书与课堂讲义可见，理论层面辩证法揭示意识运动 [精神现象学 · C001-B0002]，叙事层面冬夜旅店与钢琴声具象化了个体独处 [山谷来信 · C001-B0004]。

## 结论
两部文本在哲思与文学经验之间形成互补。''',
              },
            },
          ],
        }),
        200,
        headers: const <String, String>{
          'content-type': 'application/json; charset=utf-8',
        },
      );
    });

    final seenStages = <DeepResearchStage>[];
    final report = await researchService.runResearch(
      config: config,
      topic: '主体经验与意识展开',
      template: DeepResearchTemplate.crossBookCompare,
      selectedBooks: controller.books,
      attachments: <UserDocumentAttachment>[att],
      client: mockClient,
      onProgress: (p) => seenStages.add(p.currentStage),
    );

    expect(
      seenStages,
      containsAll(<DeepResearchStage>[
        DeepResearchStage.decompose,
        DeepResearchStage.retrieveAndRead,
        DeepResearchStage.gapFill,
        DeepResearchStage.synthesize,
      ]),
    );
    expect(report.evidenceCount, greaterThanOrEqualTo(3));
    expect(report.citations.length, 2);
    expect(
      report.citations.map((c) => c.bookId),
      containsAll(<String>['精神现象学', '山谷来信']),
    );

    for (final fmt in const <String>['md', 'docx', 'pdf']) {
      final exported = await docService.createExportedFile(
        filename: 'research_report',
        format: fmt,
        title: report.topic,
        markdownContent: report.markdown,
      );
      expect(File(exported.filePath).existsSync(), isTrue);
      expect(exported.sizeBytes, greaterThan(100));
    }
  });

  testWidgets(
    'citation jump from AiCompanionScreen reliably locates target chapter & late block in BOTH normal scroll and e-ink 80% jump-scroll modes',
    (tester) async {
      tester.view.physicalSize = const Size(390, 760);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      final longC2Source = <Map<String, dynamic>>[
        {
          'id': 'C002-B0001',
          'kind': 'heading',
          'level': 1,
          'text': 'Chapter 2',
        },
        for (var i = 2; i <= 20; i++)
          {
            'id': 'C002-B${i.toString().padLeft(4, '0')}',
            'kind': 'paragraph',
            'text':
                'Chapter two paragraph $i with sufficient length to push later blocks several viewports below the top of the screen.',
          },
      ];
      final longC2V1 = <String, String>{
        'C002-B0001': '第二章 深度引注定位测试',
        for (var i = 2; i <= 20; i++)
          'C002-B${i.toString().padLeft(4, '0')}': i == 16
              ? '这是第二章第16段，被 AI 引用精准跳转定位的目标证据段落。'
              : '第二章第 $i 段测试中文正文，用于拉长章节高度以验证远端段落引注定位。',
      };

      await _seedBook(
        storage.booksDir,
        folder: '跨章定位书',
        title: '跨章定位书',
        author: '测试作者',
        tags: <String>['文学'],
        chaptersSource: <String, List<Map<String, dynamic>>>{
          'C001': <Map<String, dynamic>>[
            {
              'id': 'C001-B0001',
              'kind': 'heading',
              'level': 1,
              'text': 'Chapter 1',
            },
            {
              'id': 'C001-B0002',
              'kind': 'paragraph',
              'text': 'Opening paragraph.',
            },
          ],
          'C002': longC2Source,
        },
        chaptersV1: <String, Map<String, String>>{
          'C001': <String, String>{
            'C001-B0001': '第一章 起点',
            'C001-B0002': '这是第一章开篇内容。',
          },
          'C002': longC2V1,
        },
      );
      await controller.reloadBooks();
      final targetBook = controller.books.firstWhere((b) => b.id == '跨章定位书');

      // Parse [跨章定位书 · 第二章 · 第16段] using AiCompanionService to verify ordinal citation mapping.
      const aiService = AiCompanionService();
      final parsedCitations = aiService.extractCitations(
        '核心论据见 [跨章定位书 · 第二章 · 第16段]。',
        controller.books,
        currentBook: targetBook,
      );
      expect(parsedCitations.length, 1);
      expect(parsedCitations.first.chapterId, 'C002');
      expect(parsedCitations.first.blockId, 'C002-B0016');

      // Case 1: Normal continuous-scroll reading mode.
      expect(controller.settings.einkMode, isFalse);
      await tester.pumpWidget(
        OpenBookApp(
          controller: controller,
          homeOverride: ReaderScreen(
            controller: controller,
            book: targetBook,
            initialChapterId: 'C002',
            initialBlockId: parsedCitations.first.blockId,
          ),
        ),
      );
      await tester.pumpAndSettle();

      final normalScrollFinder = find
          .descendant(
            of: find.byType(ReaderScreen),
            matching: find.byType(Scrollable),
          )
          .first;
      final normalPos = tester
          .state<ScrollableState>(normalScrollFinder)
          .position;
      expect(normalPos.pixels, greaterThan(0));
      expect(find.text('这是第二章第16段，被 AI 引用精准跳转定位的目标证据段落。'), findsOneWidget);

      // Case 2: Upstream 0.2.0-dev.7 e-ink 80% overlapping jump-scroll mode.
      await controller.toggleEinkMode();
      await tester.pumpWidget(
        OpenBookApp(
          controller: controller,
          homeOverride: ReaderScreen(
            controller: controller,
            book: targetBook,
            initialChapterId: 'C002',
            initialBlockId: parsedCitations.first.blockId,
            initialShowToolbar: false,
          ),
        ),
      );
      await tester.pumpAndSettle();

      final einkScrollFinder = find
          .descendant(
            of: find.byKey(const Key('eink_tap_area')),
            matching: find.byType(Scrollable),
          )
          .first;
      final einkPos = tester.state<ScrollableState>(einkScrollFinder).position;
      expect(einkPos.pixels, greaterThan(0));
      final indicatorText = tester
          .widget<Text>(find.byKey(const Key('eink_page_indicator')))
          .data!;
      expect(indicatorText, contains('第二章'));
      expect(indicatorText, isNot(startsWith('第 1 / ')));

      // Case 3: Interactive citation chip tap in AiCompanionScreen returns CitationJumpTarget cleanly.
      final navContext = tester.element(find.byType(ReaderScreen));
      final jumpFuture = Navigator.of(navContext).push<CitationJumpTarget>(
        MaterialPageRoute<CitationJumpTarget>(
          builder: (_) => AiCompanionScreen(
            controller: controller,
            currentBook: targetBook,
            currentChapterId: 'C001',
            initialMessages: <AiChatMessage>[
              AiChatMessage(
                id: 'm1',
                isUser: false,
                content: '关键证据位于第二章 [跨章定位书 · C002-B0016]。',
                citations: parsedCitations,
                createdAt: DateTime(2026, 12, 22),
              ),
            ],
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.byKey(const Key('ai_tab_chat')), findsOneWidget);
      expect(find.byKey(const Key('ai_tab_research')), findsNothing);
      expect(find.byKey(const Key('ai_tab_settings')), findsNothing);
      await tester.tap(find.byKey(const Key('ai_more_menu')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('ai_tab_research')), findsOneWidget);
      expect(find.byKey(const Key('ai_tab_settings')), findsOneWidget);
      await tester.tapAt(const Offset(10, 150));
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(const Key('citation_chip_跨章定位书_C002-B0016')));
      await tester.pumpAndSettle();

      final jumpTarget = await jumpFuture;
      expect(jumpTarget?.bookId, '跨章定位书');
      expect(jumpTarget?.chapterId, 'C002');
      expect(jumpTarget?.blockId, 'C002-B0016');
    },
  );
}

class _CaptureClient extends http.BaseClient {
  _CaptureClient(this.capture);
  final http.StreamedResponse Function(http.BaseRequest) capture;
  @override
  Future<http.StreamedResponse> send(http.BaseRequest request) async =>
      capture(request);
}

import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:openbook_mobile/data/local_storage.dart';
import 'package:openbook_mobile/models/reader_models.dart';
import 'package:openbook_mobile/models/book_models.dart';
import 'package:openbook_mobile/data/openbook_parser.dart';
import 'package:openbook_mobile/screens/git_sync_screen.dart';
import 'package:openbook_mobile/services/catalog_service.dart';
import 'package:openbook_mobile/state/app_controller.dart';
import 'package:openbook_mobile/screens/reader_screen.dart';
import 'package:path/path.dart' as p;

class _MemoryController extends AppController {
  _MemoryController(Directory root)
    : super(storage: LocalStorage(rootDir: root));
  final List<BookSummary> installed = [];
  @override
  List<BookSummary> get books => installed;
  @override
  GitRepoSource get activeRepo => const GitRepoSource(
    id: 'custom',
    name: '自定义',
    url: 'https://gitee.com/Owner/Books',
    token: 'custom-token',
  );
  @override
  List<GitRepoSource> get repos => [activeRepo, GitRepoSource.defaultPreset()];
  int saves = 0;
  @override
  Future<void> saveRepo(GitRepoSource repo) async {
    saves++;
  }

  @override
  Future<void> reloadBooks() async {}
}

class _PickerService extends CatalogService {
  _PickerService(http.Client client, this.controller)
    : super(defaultClient: client);
  final _MemoryController controller;
  String? selected;
  late List<CatalogBook> entries;
  late List<CatalogBook> customEntries;
  int browseCalls = 0;
  GitRepoSource? browsedSource;
  Future<void> prepare() async {
    entries = await super.load(GitRepoSource.defaultPreset());
    customEntries = await super.load(controller.activeRepo);
  }

  @override
  Future<List<CatalogBook>> load(
    GitRepoSource source, {
    http.Client? client,
    Directory? cacheDir,
    void Function()? onCached,
  }) async {
    browseCalls++;
    browsedSource = source;
    return source.id == GitRepoSource.defaultRepoId ? entries : customEntries;
  }

  @override
  Future<void> install(
    CatalogBook book, {
    required Directory booksDir,
    http.Client? client,
  }) async {
    selected = book.id;
    final dir = Directory(
      p.join(CatalogService.copies(booksDir).path, book.localId),
    );
    void write(String relative, Object data) {
      final file = File(p.join(dir.path, relative));
      file.parent.createSync(recursive: true);
      file.writeAsStringSync(jsonEncode(data));
    }

    write('数据/项目.json', {'title': book.title, 'edition': 'V1'});
    write('数据/原文/C001.json', [
      {'id': 'p', 'kind': 'paragraph', 'text': 'Original'},
    ]);
    write('数据/V1/C001.json', {'p': '已下载的译文'});
    controller.installed.add(
      const OpenBookParser().parseBookSummary(
        dir,
        catalogSource: book.sourceName,
      )!,
    );
  }
}

void main() {
  testWidgets(
    'directory picker lists titles and selects exactly one book without ZIP fallback',
    (tester) async {
      final root = Directory.systemTemp.createTempSync('catalog-picker-test-');
      final controller = _MemoryController(root);
      addTearDown(() => root.deleteSync(recursive: true));
      addTearDown(controller.dispose);
      final calls = <Uri>[];
      final service = _PickerService(
        MockClient((req) async {
          calls.add(req.url);
          return http.Response.bytes(
            utf8.encode(
              jsonEncode({
                'schema': 1,
                'books': [
                  for (final id in ['A', 'B'])
                    {
                      'id': id,
                      'title': '作品$id',
                      'locator': {
                        'kind': 'repo-relative',
                        'manifest': '$id/manifest.json',
                        'sha256': '0' * 64,
                      },
                    },
                ],
              }),
            ),
            200,
          );
        }),
        controller,
      );
      await tester.runAsync(service.prepare);
      await tester.pumpWidget(
        MaterialApp(
          home: GitSyncScreen(controller: controller, catalogService: service),
        ),
      );
      await tester.pumpAndSettle();
      expect(calls.map((u) => u.pathSegments.last), [
        'catalog.json',
        'catalog.json',
      ]);
      expect(service.browseCalls, 1);
      expect(service.browsedSource!.url, GitRepoSource.defaultRepoUrl);
      expect(service.browsedSource!.token, isEmpty);
      expect(controller.saves, 0);
      final itemA = service.entries.first;
      final itemB = service.entries.last;
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      for (final width in [320.0, 390.0, 1440.0]) {
        tester.view.physicalSize = Size(width, 844);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
      }
      tester.view.physicalSize = const Size(390, 844);
      await tester.pumpAndSettle();
      // Same names/IDs from another source must replace the rendered catalog,
      // but not the identities of the prior source.
      final picker = find.byKey(const Key('public_source_picker'));
      await tester.tap(picker);
      await tester.pumpAndSettle();
      await tester.tap(find.text('自定义').last);
      await tester.pumpAndSettle();
      expect(find.byKey(Key('book_card_${itemA.localId}')), findsNothing);
      expect(
        find.byKey(Key('book_card_${service.customEntries.first.localId}')),
        findsOneWidget,
      );
      await tester.tap(picker);
      await tester.pumpAndSettle();
      await tester.tap(find.text(GitRepoSource.defaultRepoName).last);
      await tester.pumpAndSettle();
      expect(find.byKey(Key('book_card_${itemA.localId}')), findsOneWidget);
      expect(find.byKey(Key('book_card_${itemB.localId}')), findsOneWidget);
      expect(find.byKey(const Key('sync_now_button')), findsNothing);
      await tester.tap(find.byKey(const Key('public_shelf_more')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('sync_now_button')), findsOneWidget);
      await tester.tap(find.byKey(const Key('shelf_list_mode')));
      await tester.pumpAndSettle();
      expect(controller.settings.shelfListMode, isTrue);
      // Explicit action fetches one book. Directory remains visible.
      await tester.tap(find.byKey(Key('catalog_action_${itemB.localId}')));
      await tester.pumpAndSettle();
      expect(service.selected, 'B');
      expect(find.text('《作品B》已可离线阅读'), findsOneWidget);
      expect(find.byKey(Key('book_card_${itemA.localId}')), findsOneWidget);
      expect(find.byKey(Key('book_card_${itemB.localId}')), findsOneWidget);
      final action = find.byKey(Key('catalog_action_${itemB.localId}'));
      expect(
        find.descendant(of: action, matching: find.text('阅读')),
        findsOneWidget,
      );
      await tester.tap(action);
      await tester.pumpAndSettle();
      expect(find.byType(ReaderScreen), findsOneWidget);
      expect(service.selected, 'B');
    },
  );
}

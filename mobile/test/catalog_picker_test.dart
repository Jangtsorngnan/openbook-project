import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:openbook_mobile/data/local_storage.dart';
import 'package:openbook_mobile/models/reader_models.dart';
import 'package:openbook_mobile/screens/git_sync_screen.dart';
import 'package:openbook_mobile/services/catalog_service.dart';
import 'package:openbook_mobile/state/app_controller.dart';

class _MemoryController extends AppController {
  _MemoryController()
    : super(storage: LocalStorage(rootDir: Directory.systemTemp));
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
  _PickerService(http.Client client) : super(defaultClient: client);
  String? selected;
  late List<CatalogBook> entries;
  int browseCalls = 0;
  GitRepoSource? browsedSource;
  Future<void> prepare() async {
    entries = await super.load(GitRepoSource.defaultPreset());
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
    return entries;
  }

  @override
  Future<void> install(
    CatalogBook book, {
    required Directory booksDir,
    http.Client? client,
  }) async {
    selected = book.id;
  }
}

void main() {
  testWidgets(
    'directory picker lists titles and selects exactly one book without ZIP fallback',
    (tester) async {
      final controller = _MemoryController();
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
      );
      await tester.runAsync(service.prepare);
      await tester.pumpWidget(
        MaterialApp(
          home: GitSyncScreen(controller: controller, catalogService: service),
        ),
      );
      final browse = find.byKey(const Key('sync_now_button'));
      await tester.ensureVisible(browse);
      await tester.tap(browse);
      await tester.pumpAndSettle();
      expect(calls.map((u) => u.pathSegments.last), ['catalog.json']);
      expect(service.browseCalls, 1);
      expect(service.browsedSource!.url, GitRepoSource.defaultRepoUrl);
      expect(service.browsedSource!.token, isEmpty);
      expect(controller.saves, 0);
      expect(
        find.text('作品A'),
        findsOneWidget,
        reason: tester
            .widgetList<Text>(find.byType(Text))
            .map((t) => t.data)
            .join('|'),
      );
      await tester.tap(find.text('作品B'));
      await tester.pumpAndSettle();
      expect(service.selected, 'B');
      expect(find.text('《作品B》已可离线阅读'), findsOneWidget);
    },
  );
}

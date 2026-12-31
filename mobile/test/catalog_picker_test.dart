import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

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
  GitRepoSource _custom = const GitRepoSource(
    id: 'custom',
    name: '自定义',
    url: 'https://gitee.com/Owner/Books',
    token: 'custom-token',
  );
  @override
  GitRepoSource get activeRepo => _custom;
  @override
  List<GitRepoSource> get repos => [
    activeRepo,
    const GitRepoSource(
      id: GitRepoSource.defaultRepoId,
      name: '旧自定义',
      url: 'https://legacy.example/catalog.json',
    ),
    GitRepoSource.defaultPreset(),
  ];
  int saves = 0;
  @override
  Future<void> saveRepo(GitRepoSource repo) async {
    saves++;
    if (repo.id == 'custom') _custom = repo;
    notifyListeners();
  }

  @override
  Future<void> reloadBooks() async {}
}

class _PickerService extends CatalogService {
  _PickerService(http.Client client, this.controller)
    : super(defaultClient: client);
  final _MemoryController controller;
  String? selected;
  Completer<void>? installGate;
  late List<CatalogBook> entries;
  late List<CatalogBook> customEntries;
  Future<List<CatalogBook>>? replacementLoad;
  int browseCalls = 0;
  GitRepoSource? browsedSource;
  Future<void> prepare() async {
    entries = await super.load(GitRepoSource.defaultPreset());
    customEntries = await super.load(controller.activeRepo);
  }

  @override
  Future<RegisteredCatalogs> loadRegistered({required String siteCatalogUrl,Directory? cacheDir,http.Client? client}) async => const RegisteredCatalogs([]);
  @override
  Future<List<CatalogBook>> load(
    GitRepoSource source, {
    http.Client? client,
    Directory? cacheDir,
    void Function()? onCached,
  }) async {
    browseCalls++;
    browsedSource = source;
    if (source.url == GitRepoSource.defaultRepoUrl) return entries;
    if (source.url == 'https://gitee.com/Owner/Books') return customEntries;
    final request = super.load(source);
    replacementLoad = request;
    return request;
  }

  @override
  Future<void> install(
    CatalogBook book, {
    required Directory booksDir,
    http.Client? client,
  }) async {
    selected = book.id;
    if (installGate != null) await installGate!.future;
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
    write('数据/译文/zh/V1/C001.json', {'p': '已下载的译文'});
    write('.openbook-receipt.json', {
      'catalog': book.catalog.toString(),
      'id': book.id,
      'sourceName': book.sourceName,
      'files': {},
      'manifestDigest': 'legacy',
    });
    controller.installed.removeWhere((entry) => entry.id == book.localId);

    controller.installed.add(
      const OpenBookParser().parseBookSummary(
        dir,
        catalogSource: book.sourceName,
      )!,
    );
  }
}


class _RegistryPickerService extends CatalogService {
  _RegistryPickerService(http.Client client):super(defaultClient:client);
  static const registered=GitRepoSource(id:'registered',name:'登记库',url:'https://registered.example/catalog.json');
  List<CatalogBook> fixture=[];
  bool stale=false;
  int covers=0,downloads=0,loads=0,cachedLoads=0;
  final hold=Completer<Uint8List?>();
  Future<void> prepare() async {fixture=await super.load(registered);}
  @override
  Future<RegisteredCatalogs> loadRegistered({required String siteCatalogUrl,Directory? cacheDir,http.Client? client}) async =>
      RegisteredCatalogs([registered],stale:stale);
  @override
  Future<List<CatalogBook>> load(GitRepoSource source,{http.Client? client,Directory? cacheDir,void Function()? onCached}) async {
    if(source.id!=registered.id)return [];
    loads++;return fixture;
  }
  @override
  Future<List<CatalogBook>> loadCached(GitRepoSource source,Directory cacheDir) async {cachedLoads++;return fixture;}
  @override
  Future<Uint8List?> loadCover(CatalogBook book){covers++;return covers==1?hold.future:Future.value(null);}
  @override
  Future<void> install(CatalogBook book,{required Directory booksDir,http.Client? client}) async {downloads++;}
}

void main() {
  testWidgets('expired registration prevents queued covers, uncached downloads and live directory requests', (tester) async {
    final root=Directory.systemTemp.createTempSync('registry-picker-test-');
    addTearDown(()=>root.deleteSync(recursive:true));
    final controller=_MemoryController(root);addTearDown(controller.dispose);
    final service=_RegistryPickerService(MockClient((_) async=>http.Response.bytes(utf8.encode(jsonEncode({
      'schema':1,'books':[for(final id in ['a','b']){'id':id,'title':'登记书$id','path':id,
        'cover':'数据/资源/封面.png','locator':{'kind':'repo-relative','manifest':'$id/manifest.json','sha256':'0'*64}}],
    })),200,headers:{'content-type':'application/json; charset=utf-8'})));
    await tester.runAsync(service.prepare);
    tester.view.devicePixelRatio=1;tester.view.physicalSize=const Size(390,844);addTearDown(tester.view.reset);
    await tester.pumpWidget(MaterialApp(home:GitSyncScreen(controller:controller,catalogService:service)));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('public_source_picker')));await tester.pumpAndSettle();
    await tester.tap(find.text('登记库').last);await tester.pumpAndSettle();
    expect(service.loads,1);expect(service.covers,1);
    void expectEachRegisteredCard(){
      expect(service.fixture.length,2);
      for(final book in service.fixture){
        // A generated cover also prints the title, so count cards by identity
        // and require a single metadata title within each card.
        final card=find.byKey(Key('book_card_${book.localId}'));
        expect(card,findsOneWidget);
        expect(find.descendant(of:card,matching:find.byWidgetPredicate(
          (widget)=>widget is Text&&widget.data==book.title&&widget.maxLines==1,
        )),findsOneWidget);
      }
    }
    expectEachRegisteredCard();
    service.stale=true;
    await tester.tap(find.byKey(const Key('public_shelf_more')));await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('sync_now_button')));await tester.pumpAndSettle();
    expect(find.text('离线目录'),findsOneWidget);
    expect(service.cachedLoads,1);expect(service.loads,1);
    expectEachRegisteredCard();
    service.hold.complete(null);await tester.pumpAndSettle();
    expect(service.covers,1,reason:'second queued cover must not start after registration expires');
    expect(service.downloads,0);
    final acquire=find.text('获取');
    expect(acquire,findsNWidgets(2));
    final actions=find.ancestor(of:acquire,matching:find.byType(TextButton));
    expect(actions,findsNWidgets(2));
    for(final button in tester.widgetList<TextButton>(actions)) {
      expect(button.onPressed,isNull);
    }
  });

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
          home: Builder(
            builder: (context) => Scaffold(
              body: TextButton(
                onPressed: () => Navigator.of(context).push(
                  MaterialPageRoute<void>(
                    builder: (_) => GitSyncScreen(
                      controller: controller,
                      catalogService: service,
                    ),
                  ),
                ),
                child: const Text('打开公共书架'),
              ),
            ),
          ),
        ),
      );
      await tester.tap(find.text('打开公共书架'));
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
      await tester.tap(find.byKey(const Key('public_shelf_more')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('source_settings_toggle')));
      await tester.pumpAndSettle();
      final url = find.byKey(const Key('git_repo_url_input'));
      await tester.ensureVisible(url);
      await tester.enterText(url, 'https://replacement.example/catalog.json');
      final save = find.text('保存配置');
      await tester.ensureVisible(save);
      // The replacement directory really uses CatalogService + MockClient.
      // Run this network/stream operation on real time, not Flutter fakeAsync.
      await tester.runAsync(() async {
        await tester.tap(save);
        for (var i = 0; i < 100 && service.replacementLoad == null; i++) {
          await Future<void>.delayed(const Duration(milliseconds: 10));
        }
        await service.replacementLoad!.timeout(const Duration(seconds: 5));
      });
      await tester.pumpAndSettle();
      expect(calls.last, Uri.parse('https://replacement.example/catalog.json'));
      expect(
        service.browsedSource?.url,
        'https://replacement.example/catalog.json',
      );
      final returnShelf = find.byKey(const Key('source_settings_toggle'));
      await tester.ensureVisible(returnShelf);
      await tester.tap(returnShelf);
      await tester.pumpAndSettle();
      final replacement = CatalogService.localId(
        Uri.parse('https://replacement.example/catalog.json'),
        'A',
      );
      expect(find.byKey(Key('book_card_$replacement')), findsOneWidget);
      expect(
        find.byKey(Key('book_card_${service.customEntries.first.localId}')),
        findsNothing,
      );

      await tester.tap(picker);
      await tester.pumpAndSettle();
      await tester.tap(find.text(GitRepoSource.defaultRepoName).last);
      await tester.pumpAndSettle();
      expect(find.byKey(Key('book_card_${itemA.localId}')), findsOneWidget);
      expect(find.byKey(Key('book_card_${itemB.localId}')), findsOneWidget);
      if (find.byKey(const Key('sync_now_button')).evaluate().isEmpty) {
        await tester.tap(find.byKey(const Key('public_shelf_more')));
        await tester.pumpAndSettle();
      }
      expect(find.byKey(const Key('sync_now_button')), findsOneWidget);
      await tester.tap(find.byKey(const Key('shelf_list_mode')));
      await tester.pumpAndSettle();
      expect(controller.settings.shelfListMode, isTrue);
      // Both the labeled action and card invite the same one-book acquisition.
      expect(
        find.descendant(
          of: find.byKey(Key('catalog_action_${itemB.localId}')),
          matching: find.text('获取'),
        ),
        findsOneWidget,
      );
      await tester.tap(find.byKey(Key('book_card_${itemB.localId}')));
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
      // Updating an installed copy must block its reader and the back route.
      final update = find.byKey(Key('catalog_update_${itemB.localId}'));
      service.installGate = Completer<void>();
      await tester.tap(update);
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(Key('book_card_${itemB.localId}')));
      await tester.pumpAndSettle();
      expect(find.byType(ReaderScreen), findsNothing);
      await tester.pageBack();
      await tester.pumpAndSettle();
      expect(find.byType(GitSyncScreen), findsOneWidget);
      service.installGate!.complete();
      await tester.pumpAndSettle();
      await tester.tap(action);
      await tester.pumpAndSettle();
      expect(find.byType(ReaderScreen), findsOneWidget);
      expect(service.selected, 'B');
    },
  );
}

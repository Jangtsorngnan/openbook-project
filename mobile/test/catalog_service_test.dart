import 'dart:convert';
import 'dart:io';

import 'package:crypto/crypto.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:openbook_mobile/data/local_storage.dart';
import 'package:openbook_mobile/models/reader_models.dart';
import 'package:openbook_mobile/services/catalog_service.dart';
import 'package:openbook_mobile/services/git_sync_service.dart';
import 'package:path/path.dart' as p;

http.Response _registryResponse(String body,int status,{Map<String,String> headers=const {}})=>
    http.Response.bytes(utf8.encode(body),status,headers:{'content-type':'application/json; charset=utf-8',...headers});

void main() {
  test('registry verification timestamp preserves newer withdrawal and does not renew reads', () async {
    final root=await Directory.systemTemp.createTemp('registered-timestamps-');
    addTearDown(()=>root.deleteSync(recursive:true));
    final site=Uri.parse('https://site.example/api/public-sources'),git=Uri.parse(CatalogService.registryUrl);
    const url='https://books.example/catalog.json';
    final row={'id':sha256.convert(utf8.encode(url)).toString(),'url':url,'kind':'community',
      'name':List.filled(40,'书').join(),'category':List.filled(40,'📚').join(),'description':'','status':'active'};
    final cache=File(p.join(root.path,'registered-sources-v1.json'));
    final now=DateTime.now().millisecondsSinceEpoch;
    final older=now-30000,newer=now-10000;
    final calls=<Uri>[];
    var phase=0;
    final invalidRows=<Map<String,String>>[
      {...row}..remove('category'), {...row}..remove('description'), {...row}..remove('status'),
      {...row,'url':'https://raw.githubusercontent.com/OWNER/books/main/catalog.json','id':sha256.convert(utf8.encode('https://raw.githubusercontent.com/OWNER/books/main/catalog.json')).toString()},
    ];
    final client=MockClient((r) async {
      calls.add(r.url);
      if(r.url==site){
        if(phase==0)return _registryResponse(jsonEncode([row]),200,headers:{'x-openbook-registry':'git','x-openbook-registry-time':'$older'});
        if(phase==1)return _registryResponse('[]',200,headers:{'x-openbook-registry':'cache','x-openbook-registry-time':'$newer'});
        if(phase==2)return _registryResponse(jsonEncode([row]),200,headers:{'x-openbook-registry':'git','x-openbook-registry-time':'$older'});
        if(phase==3)return _registryResponse(jsonEncode([row]),200,headers:{'x-openbook-registry':'cache','x-openbook-registry-time':'$older'});
        if(phase==4)return _registryResponse(jsonEncode([row]),200,headers:{'x-openbook-registry':'git','x-openbook-registry-time':'${now+999999}'});
        if(phase==5)return _registryResponse(jsonEncode([row]),200,headers:{'x-openbook-registry':'git'});
        if(phase==7)return _registryResponse('[]',200,headers:{'x-openbook-registry':'configured'});
        if(phase>=9&&phase<25)return _registryResponse(jsonEncode([invalidRows[(phase-9)%4]]),200,headers:{'x-openbook-registry':phase<13||phase>=17&&phase<21?'git':'cache','x-openbook-registry-time':'${DateTime.now().millisecondsSinceEpoch}'});
      }
      if(r.url==git&&(phase==6||(phase>=9&&phase<17)))return _registryResponse(jsonEncode({'schema':1,'revision':'direct','sources':[row]}),200);
      return _registryResponse('unavailable',503);
    });
    final service=CatalogService(defaultClient:client);
    Future<RegisteredCatalogs> load()=>service.loadRegistered(siteCatalogUrl:'https://site.example/catalog.json',cacheDir:root);
    Future<int> stamp() async => (jsonDecode(await cache.readAsString()) as Map)['at'] as int;
    final first=await load();expect(first.sources.length,1);expect(first.stale,isFalse);expect(await stamp(),older);expect(calls,[site]);
    // Backend stale snapshot is newer and includes a withdrawal; fixed Git is
    // still tried first. Preserve its actual verification time, not read time.
    phase=1;calls.clear();final withdrawn=await load();
    expect(calls,[site,git]);expect(withdrawn.stale,isTrue);expect(withdrawn.sources,isEmpty);expect(await stamp(),newer);
    for(final stage in [2,3,4,5]){
      phase=stage;calls.clear();final old=await load();
      expect(calls,[site,git]);expect(old.stale,isTrue);expect(old.sources,isEmpty);expect(await stamp(),newer);
    }
    // Direct fixed root success establishes a new verified timestamp.
    phase=6;calls.clear();final before=DateTime.now().millisecondsSinceEpoch;
    final direct=await load();expect(calls,[site,git]);expect(direct.sources.length,1);expect(direct.stale,isFalse);
    expect(await stamp(),inInclusiveRange(before,DateTime.now().millisecondsSinceEpoch));
    for(var stage=9;stage<17;stage++){
      if(await cache.exists())await cache.delete();
      phase=stage;calls.clear();final valid=await load();expect(calls,[site,git]);expect(valid.sources.single.id,row['id']);expect(valid.stale,isFalse);
    }
    for(var stage=17;stage<25;stage++){
      if(await cache.exists())await cache.delete();
      phase=stage;calls.clear();final rejected=await load();expect(calls,[site,git]);expect(rejected.sources,isEmpty);
    }
    phase=7;calls.clear();final configured=await load();expect(configured.sources,isEmpty);expect(configured.stale,isFalse);expect(calls,[site]);
    // A legacy cache without a verification timestamp must not gain one by
    // being opened offline, or revive a community source as current.
    await cache.writeAsString(jsonEncode({'schema':1,'revision':'legacy','sources':[row]}));
    phase=8;calls.clear();final legacy=await load();
    expect(calls,[site,git]);expect(legacy.sources,isEmpty);expect((jsonDecode(await cache.readAsString()) as Map).containsKey('at'),isFalse);
  });

  test('fixed public registry honors configured emptiness, strict Git rows, and cached read-only directory', () async {
    final root=await Directory.systemTemp.createTemp('registered-sources-');
    addTearDown(()=>root.deleteSync(recursive:true));
    final site=Uri.parse('https://site.example/api/public-sources');
    final git=Uri.parse(CatalogService.registryUrl);
    const url='https://raw.githubusercontent.com/owner/books/main/catalog.json';
    final uri=Uri.parse(url),id=sha256.convert(utf8.encode(url)).toString();
    final row={'id':id,'url':url,'kind':'community','status':'active','name':'Community','category':'test','description':''};
    final disabledUrl='https://books.example/disabled/catalog.json';
    final disabled={...row,'id':sha256.convert(utf8.encode(disabledUrl)).toString(),'url':disabledUrl,'status':'disabled'};
    final official=CatalogService.catalogUri(GitRepoSource.defaultPreset()).toString();
    var phase=0;
    final calls=<Uri>[];
    String envelope(List<Map<String,String>> rows)=>jsonEncode({'schema':1,'revision':'r1','sources':rows});
    final client=MockClient((r) async {
      calls.add(r.url);
      if(r.url==site && phase==0)return _registryResponse('[]',200,headers:{'x-openbook-registry':'configured'});
      if(r.url==site && phase==5)return _registryResponse(jsonEncode([{'id':id,'url':url,'kind':'community','name':'Community'}]),200);
      if(r.url==git && phase==1)return _registryResponse(envelope([{...row,'name':List.filled(40,'书').join(),'category':List.filled(40,'📚').join()},disabled]),200);
      if(r.url==git && phase==6)return _registryResponse(envelope([{...row,'name':List.filled(41,'书').join()}]),200);
      if(r.url==git && phase==7)return _registryResponse(envelope([{...row,'description':'bad\u0085'}]),200);
      if(r.url==git && phase==2)return _registryResponse(envelope([row,{...row,'name':'Duplicate'}]),200);
      if(r.url==git && phase==3)return _registryResponse(envelope([{...row,'id':sha256.convert(utf8.encode(official)).toString(),'url':official,'kind':'official'}]),200);
      if(r.url==uri && phase==1)return _registryResponse(jsonEncode({'schema':1,'books':[{'id':'one','path':'Book','title':'Fixture','locator':{'kind':'repo-relative','manifest':'Book/manifest.json','sha256':'a'*64}}]}),200);
      return _registryResponse('unavailable',503);
    });
    final service=CatalogService(defaultClient:client);
    Future<RegisteredCatalogs> registered({String configured='https://site.example/api/public-library/catalog.json'})=>service.loadRegistered(siteCatalogUrl:configured,cacheDir:root);
    final configured=await registered();
    expect(configured.sources,isEmpty);expect(configured.stale,isFalse);expect(calls,[site]);
    phase=1;calls.clear();
    final live=await registered(configured:'');expect(calls,[git]);expect(live.sources.single.id,id);expect(live.stale,isFalse);
    expect((await service.load(live.sources.single,cacheDir:root)).single.id,'one');
    phase=2;calls.clear();final duplicate=await registered();
    expect(calls,[site,git]);expect(duplicate.stale,isTrue);expect(duplicate.sources.single.id,id);
    phase=3;calls.clear();final rejectedBuiltin=await registered();
    expect(rejectedBuiltin.stale,isTrue);expect(rejectedBuiltin.sources.single.id,id);
    phase=4;calls.clear();final stale=await registered();
    expect(stale.stale,isTrue);expect(stale.sources.single.id,id);
    calls.clear();expect((await service.loadCached(stale.sources.single,root)).single.id,'one');expect(calls,isEmpty);
    phase=6;calls.clear();final oversized=await registered();expect(oversized.stale,isTrue);expect(oversized.sources.single.id,id);
    phase=7;calls.clear();final control=await registered();expect(control.stale,isTrue);expect(control.sources.single.id,id);
    phase=5;calls.clear();final legacy=await registered();expect(legacy.sources.single.id,id);expect(legacy.stale,isFalse);expect(calls,[site]);
  });

  test('official site is preferred, then GitHub, then the same offline cache', () async {
    final root = await Directory.systemTemp.createTemp('official-site-');
    addTearDown(() => root.deleteSync(recursive: true));
    final official = CatalogService.catalogUri(GitRepoSource.defaultPreset());
    final site = Uri.parse('https://official.example/catalog.json');
    final calls = <Uri>[];
    final files = {
      '数据/项目.json': utf8.encode(jsonEncode({'title': 'Official', 'source_language': 'en'})),
      '数据/原文/C001.json': utf8.encode(jsonEncode([{
        'id': 'C001-B0001', 'kind': 'paragraph', 'text': 'Original',
      }])),
    };
    final manifest = utf8.encode(jsonEncode({
      'id': 'A', 'schema': 1, 'files': [
        for (final entry in files.entries)
          {'path': entry.key, 'bytes': entry.value.length,
            'sha256': sha256.convert(entry.value).toString()},
      ],
    }));
    final body = jsonEncode({
      'schema': 1,
      'books': [{
        'id': 'A',
        'title': 'Official',
        'path': 'A',
        'source_language': 'en',
        'translation_languages': ['de', 'es', 'fr', 'ja', 'ru', 'zh'],
        'edition': 'JA',
        'edition_languages': {'JA': 'ja'},
        'locator': {
          'kind': 'repo-relative',
          'manifest': 'A/manifest.json',
          'sha256': sha256.convert(manifest).toString(),
        },
      }],
    });
    var stage = 0;
    final client = MockClient((request) async {
      calls.add(request.url);
      if (request.url == site && stage == 0 ||
          request.url == official && stage == 1) {
        return http.Response(body, 200);
      }
      if (stage == 0 && request.url.host == site.host &&
          request.url != site) {
        return http.Response('bad mirror payload', 200);
      }
      if (stage <= 1 && request.url.host == official.host) {
        final relative = request.url.pathSegments.skip(official.pathSegments.length - 1).join('/');
        if (relative == 'A/manifest.json') return http.Response.bytes(manifest, 200);
        if (relative.startsWith('A/') && files.containsKey(relative.substring(2))) {
          return http.Response.bytes(files[relative.substring(2)]!, 200);
        }
      }
      return http.Response('unavailable', 503);
    });
    final service = CatalogService(defaultClient: client);
    var cached = false;
    Future<List<CatalogBook>> load() => service.loadOfficial(
      siteCatalogUrl: site.toString(), cacheDir: root, onCached: () => cached = true,
    );
    final fromSite = (await load()).single;
    expect(calls, [site]);
    expect(fromSite.catalog, official);
    expect(fromSite.shelfSummary().languageSummary(maxTranslations: 2), '原 英 · 译 中 日');
    expect(fromSite.shelfSummary().languageSummary(), '原 英 · 译 中 日 德 西 法 俄');
    expect(fromSite.manifest, site.resolve('A/manifest.json'));
    expect(fromSite.fallbackManifest, official.resolve('A/manifest.json'));
    final storage = LocalStorage(rootDir: Directory(p.join(root.path, 'private')));
    await service.install(fromSite, booksDir: storage.booksDir);
    final installed = (await storage.listBooks()).single;
    expect(installed.id, fromSite.localId);
    expect(CatalogService.receipt(Directory(installed.dirPath))?['catalog'], official.toString());
    expect(calls.contains(site.resolve('A/manifest.json')), isTrue);
    expect(calls.contains(official.resolve('A/manifest.json')), isTrue);
    stage = 1;
    calls.clear();
    final fromGit = (await load()).single;
    expect(calls, [site, official]);
    expect(fromGit.localId, fromSite.localId);
    await service.install(fromGit, booksDir: storage.booksDir);
    expect((await storage.listBooks()).single.id, installed.id);
    expect(cached, isFalse);
    stage = 2;
    calls.clear();
    final offline = (await load()).single;
    expect(calls, [site, official]);
    expect(offline.localId, fromSite.localId);
    expect(cached, isTrue);
    await expectLater(service.install(offline, booksDir: storage.booksDir), throwsA(isA<Exception>()));
    expect((await storage.listBooks()).single.id, installed.id);
    expect(root.listSync().whereType<File>().length, 1);
    final settings = const AppSettings().copyWith(officialCatalogUrl: site.toString());
    expect(AppSettings.fromJson(settings.toJson()).officialCatalogUrl, site.toString());
    expect(() => CatalogService.officialTransportUri('https://a:b@official.example/catalog.json'), throwsA(isA<Exception>()));
  });

  test('Only safe lightweight same-origin cover previews are fetched, never chapter or manifest', () async {
    final seen = <Uri>[];
    const source = GitRepoSource(
      id: 'cover',
      name: '封面',
      url: 'https://example.test/catalog.json',
    );
    final catalog = {
      'schema': 1,
      'books': [
        for (final entry in [
          ('safe', '数据/资源/封面.svg'),
          ('bad', 'https://elsewhere.test/cover.svg'),
          ('traversal', '../private.svg'),
          ('unsafe', '数据/资源/封面.svg'),
          ('large', '数据/资源/封面.svg'),
          ('huge', '数据/资源/封面.svg'),
          ('cycle', '数据/资源/封面.svg'),
          ('viewbox', '数据/资源/封面.svg'),
        ])
          {
            'id': entry.$1,
            'path': entry.$1,
            'title': entry.$1,
            'cover': entry.$2,
            'locator': {
              'kind': 'repo-relative',
              'manifest': '${entry.$1}/manifest.json',
              'sha256': '0' * 64,
            },
          },
      ],
    };
    final client = MockClient((request) async {
      seen.add(request.url);
      if (request.url.path.endsWith('catalog.json'))
        return http.Response.bytes(utf8.encode(jsonEncode(catalog)), 200);
      if (request.url.path.contains('/unsafe/'))
        return http.Response(
          '<svg xmlns="http://www.w3.org/2000/svg"><image href="https://private.test/file"/></svg>',
          200,
        );
      if (request.url.path.contains('/large/'))
        return http.Response('x' * (257 * 1024), 200);
      if (request.url.path.contains('/viewbox/'))
        return http.Response(
          '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 1100"><rect width="800" height="1100" fill="#345678"/></svg>',
          200,
        );
      if (request.url.path.contains('/huge/'))
        return http.Response(
          '<svg xmlns="http://www.w3.org/2000/svg" width="800000" height="110" viewBox="0 0 80 110"><rect/></svg>',
          200,
        );
      if (request.url.path.contains('/cycle/'))
        return http.Response(
          '<svg xmlns="http://www.w3.org/2000/svg" width="80" height="110" viewBox="0 0 80 110"><defs><pattern id="x"><rect fill="url(#x)"/></pattern></defs><rect fill="url(#x)"/></svg>',
          200,
        );
      return http.Response(
        '<svg xmlns="http://www.w3.org/2000/svg" width="80" height="110" viewBox="0 0 80 110"><defs><pattern id="linen"><rect width="2" height="2" fill="#345678"/></pattern></defs><rect width="80" height="110" fill="url(#linen)"/></svg>',
        200,
      );
    });
    final service = CatalogService(defaultClient: client);
    final entries = await service.load(source);
    expect(seen.length, 1);
    expect(
      entries.where((b) => b.id == 'safe').single.coverUri?.host,
      'example.test',
    );
    final safe = await service.loadCover(entries.first);
    expect(safe, isNotNull);
    expect(await service.loadCover(entries[1]), isNull);
    expect(await service.loadCover(entries[2]), isNull);
    expect(await service.loadCover(entries[3]), isNull);
    expect(await service.loadCover(entries[4]), isNull);
    expect(await service.loadCover(entries[5]), isNull);
    expect(await service.loadCover(entries[6]), isNull);
    expect(await service.loadCover(entries[7]), isNotNull);
    expect(seen.length, 7);
    expect(
      seen.every(
        (uri) =>
            uri.host == 'example.test' && !uri.path.endsWith('manifest.json'),
      ),
      isTrue,
    );
  });

  const service = CatalogService();
  final sources = ['a', 'b']
      .map(
        (name) => GitRepoSource(
          id: name,
          name: name,
          url: 'https://$name.example/catalog.json',
        ),
      )
      .toList();

  test('shared catalog address contract', () {
    final fixture = jsonDecode(
      File('../app/tests/fixtures/source-links.json').readAsStringSync(),
    ) as Map;
    expect(
      CatalogService.catalogUri(GitRepoSource.defaultPreset()).toString(),
      fixture['official_url'],
    );
    for (final raw in fixture['cases'] as List) {
      final source = GitRepoSource(
        id: 'fixture',
        name: 'fixture',
        url: raw['input'] as String,
      );
      if (raw['expected'] == null) {
        expect(
          () => CatalogService.catalogUri(source),
          throwsA(isA<GitSyncException>()),
          reason: source.url,
        );
      } else {
        expect(
          CatalogService.catalogUri(source).toString(),
          raw['expected'],
          reason: source.url,
        );
      }
    }
  });

  test('validated directory cache is independent and survives offline/malformed refresh', () async {
    final root = await Directory.systemTemp.createTemp(
      'openbook-catalog-cache-',
    );
    addTearDown(() => root.delete(recursive: true));
    final valid = MockClient(
      (r) async => http.Response(
        jsonEncode({
          'schema': 1,
          'books': [
            {
              'id': 'id',
              'title': 'cached',
              'locator': {
                'kind': 'repo-relative',
                'manifest': 'id/manifest.json',
                'sha256': '0' * 64,
              },
            },
          ],
        }),
        200,
      ),
    );
    final broken = MockClient(
      (r) async => http.Response('{"schema":1,"books":[{}]}', 200),
    );
    final offline = MockClient(
      (r) async => throw const SocketException('offline'),
    );
    var cached = false;
    expect(
      (await service.load(
        sources.first,
        client: valid,
        cacheDir: root,
        onCached: () => cached = true,
      )).single.title,
      'cached',
    );
    expect(cached, isFalse);
    expect(
      (await const CatalogService().load(
        sources.first,
        client: offline,
        cacheDir: root,
        onCached: () => cached = true,
      )).single.title,
      'cached',
    );
    expect(cached, isTrue);
    cached = false;
    expect(
      (await service.load(
        sources.first,
        client: broken,
        cacheDir: root,
        onCached: () => cached = true,
      )).single.title,
      'cached',
    );
    expect(cached, isTrue);
    await expectLater(
      service.load(sources.last, client: offline, cacheDir: root),
      throwsA(isA<SocketException>()),
    );
    expect(root.listSync().whereType<File>(), hasLength(1));
  });

  test('catalog URLs are explicit; discovery never needs Git credentials or unselected content', () async {
    expect(
      CatalogService.catalogUri(GitRepoSource.defaultPreset()).host,
      'raw.githubusercontent.com',
    );
    final requests = <Uri>[];
    final empty = MockClient((r) async {
      requests.add(r.url);
      expect(r.headers.containsKey('authorization'), isFalse);
      expect(r.followRedirects, isFalse);
      return http.Response('{"schema":1,"books":[]}', 200);
    });
    expect(await service.load(sources.first, client: empty), isEmpty);
    expect(requests.map((r) => r.path), ['/catalog.json']);
  });

  test('download, offline scan, failed refresh, independent removal, and locally edited copies', () async {
    final root = await Directory.systemTemp.createTemp(
      'openbook-native-catalog-',
    );
    addTearDown(() => root.delete(recursive: true));
    final storage = LocalStorage(rootDir: root);
    var corrupt = false;
    final requests = <Uri>[];
    final client = MockClient((req) async {
      final url = req.url;
      requests.add(url);
      final files = {
        '数据/项目.json': utf8.encode(
          jsonEncode({'title': 'Same title', 'source_language': 'en'}),
        ),
        '数据/原文/C001.json': utf8.encode(
          jsonEncode([
            {
              'id': 'C001-B0001',
              'kind': 'paragraph',
              'text': 'source ${url.host}',
            },
          ]),
        ),
      };
      final manifest = utf8.encode(
        jsonEncode({
          'id': 'same',
          'schema': 1,
          'files': [
            for (final e in files.entries)
              {
                'path': e.key,
                'bytes': e.value.length,
                'sha256': sha256.convert(e.value).toString(),
              },
          ],
        }),
      );
      final path = url.pathSegments.join('/');
      if (path == 'catalog.json')
        return http.Response.bytes(
          utf8.encode(
            jsonEncode({
              'schema': 1,
              'books': [
                for (final id in ['same', 'other'])
                  {
                    'id': id,
                    'title': 'Same title',
                    'locator': {
                      'kind': 'repo-relative',
                      'manifest': '$id/manifest.json',
                      'sha256': sha256.convert(manifest).toString(),
                    },
                  },
              ],
            }),
          ),
          200,
        );
      if (path == 'same/manifest.json')
        return http.Response.bytes(manifest, 200);
      if (path.startsWith('same/')) {
        final bytes = files[path.substring(5)]!;
        return http.Response.bytes(
          corrupt ? List.filled(bytes.length, 32) : bytes,
          200,
        );
      }
      fail('Unselected book fetched: $path');
    });
    final choices = <CatalogBook>[];
    for (final source in sources) {
      final books = await service.load(source, client: client);
      choices.add(books.first);
      await service.install(
        books.first,
        booksDir: storage.booksDir,
        client: client,
      );
    }
    final both = await storage.listBooks();
    expect(both.map((b) => b.catalogSource), unorderedEquals(['a', 'b']));
    expect(both.map((b) => b.id).toSet().length, 2);
    expect(requests.where((u) => u.pathSegments.contains('other')), isEmpty);
    final a = both.singleWhere((b) => b.catalogSource == 'a'),
        b = both.singleWhere((b) => b.catalogSource == 'b');
    final file = File(p.join(a.dirPath, '数据', '原文', 'C001.json'));
    final old = await file.readAsBytes();
    await storage.saveProgress(
      ReadingProgress(
        bookId: a.id,
        chapterId: 'C001',
        pageIndex: 3,
        edition: 'V1',
        updatedAt: DateTime.now(),
      ),
    );
    corrupt = true;
    await expectLater(
      service.install(
        choices.first,
        booksDir: storage.booksDir,
        client: client,
      ),
      throwsA(isA<GitSyncException>()),
    );
    expect(await file.readAsBytes(), old);
    await service.remove(Directory(b.dirPath), booksDir: storage.booksDir);
    expect((await storage.listBooks()).single.id, a.id);
    final note = File(p.join(a.dirPath, 'my-note.txt'));
    await note.writeAsString('mine');
    await expectLater(
      service.remove(Directory(a.dirPath), booksDir: storage.booksDir),
      throwsA(isA<GitSyncException>()),
    );
    expect(await note.readAsString(), 'mine');
    await note.delete();
    await service.remove(Directory(a.dirPath), booksDir: storage.booksDir);
    expect(await storage.listBooks(), isEmpty);
    corrupt = false;
    await service.install(
      choices.first,
      booksDir: storage.booksDir,
      client: client,
    );
    final again = (await storage.listBooks()).single;
    expect(again.id, a.id);
    expect((await storage.loadAllProgress())[again.id]?.pageIndex, 3);
    expect(await file.readAsBytes(), old);
    final cached = Directory(again.dirPath);
    await cached.rename(p.join(cached.parent.path, '.previous-${again.id}'));
    final partial = await CatalogService.copies(storage.booksDir)
        .createTemp('.incoming-');
    expect((await LocalStorage(rootDir: root).listBooks()).single.id, again.id);
    expect(await partial.exists(), isFalse);
    expect(await file.readAsBytes(), old);
  });
}

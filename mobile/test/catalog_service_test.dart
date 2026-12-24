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

void main() {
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

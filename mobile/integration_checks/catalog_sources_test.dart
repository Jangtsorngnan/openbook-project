// Explicit cross-platform protocol acceptance (not part of the offline unit suite).
// From mobile/: flutter test integration_checks/catalog_sources_test.dart
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:openbook_mobile/data/local_storage.dart';
import 'package:openbook_mobile/models/reader_models.dart';
import 'package:openbook_mobile/services/catalog_service.dart';
import 'package:openbook_mobile/services/git_sync_service.dart';
import 'package:path/path.dart' as p;

void main() {
  test('discover, download, read offline, safely update/remove and redownload', () async {
    final root = await Directory.systemTemp.createTemp(
      'openbook-catalog-test-',
    );
    addTearDown(() => root.delete(recursive: true));
    final store = LocalStorage(rootDir: Directory(p.join(root.path, 'app')));
    await store.ensureDirectories();
    final books = store.booksDir;
    const service = CatalogService();
    var tree = '', online = true;
    String? disconnectAt;
    final requests = <String>[];
    final client = MockClient((req) async {
      expect(req.url.origin, 'https://fixture.example');
      expect(req.headers.containsKey('authorization'), isFalse);
      final route = req.url.pathSegments.join('/');
      requests.add(route);
      if (!online || route == disconnectAt)
        throw const SocketException('offline fixture');
      final file = File(p.joinAll([tree, ...req.url.pathSegments]));
      return file.existsSync()
          ? http.Response.bytes(file.readAsBytesSync(), 200)
          : http.Response('', 404);
    });
    addTearDown(client.close);
    Future<void> publish(int revision, [String fault = 'none']) async {
      tree = p.join(root.path, 'r$revision-$fault');
      final r = await Process.run(Platform.isWindows ? 'python' : 'python3', [
        '../app/tests/source_fixture.py',
        '--export',
        tree,
        '--revision',
        '$revision',
        '--fault',
        fault,
      ]);
      expect(r.exitCode, 0, reason: r.stderr.toString());
    }

    Future<CatalogBook> lookup(String source) async {
      final entries = await service.load(
        GitRepoSource(
          id: source,
          name: source,
          url: 'https://fixture.example/$source/catalog.json',
        ),
        client: client,
      );
      expect(entries.map((e) => e.id), ['shared', 'untouched']);
      return entries.first;
    }

    Future<void> install(CatalogBook b) =>
        service.install(b, booksDir: books, client: client);
    Directory dir(CatalogBook b) =>
        Directory(p.join(CatalogService.copies(books).path, b.localId));
    Future<String?> read(CatalogBook b) async {
      // Discover from the actual local shelf (not the receipt or staging folder).
      final found = (await store.listBooks()).singleWhere(
        (x) => x.id == b.localId,
      );
      expect(found.title, b.title);
      expect(found.catalogSource, b.sourceName);
      expect(found.editionLanguages, containsPair('JA', 'ja'));
      return store.parser
          .loadChapter(found, 'C001', edition: 'JA')
          .blocks
          .single
          .translatedText;
    }

    await publish(1);
    final a = await lookup('A'), b = await lookup('B');
    expect(requests, ['A/catalog.json', 'B/catalog.json']);
    expect(a.id, b.id);
    expect(a.localId, isNot(b.localId));
    await install(a);
    await install(b);
    final before = requests.length;
    online = false;
    expect(await read(a), '日本語 A/shared/r1');
    expect(await read(b), '日本語 B/shared/r1');
    expect(requests.length, before);
    await store.saveProgress(
      ReadingProgress(
        bookId: a.localId,
        chapterId: 'C001',
        blockId: 'C001-B0001',
        edition: 'JA',
        updatedAt: DateTime.utc(2020),
      ),
    );
    online = true;
    for (final fault in [
      'manifest-hash',
      'file-hash',
      'file-size',
      'empty-path',
      'missing-file',
      'empty-original',
      'invalid-heading-level',
      'uppercase-original',
    ]) {
      await publish(2, fault);
      await expectLater(
        install(await lookup('A')),
        throwsA(isA<GitSyncException>()),
      );
      expect(await read(a), '日本語 A/shared/r1', reason: fault);
      expect(await read(b), '日本語 B/shared/r1');
    }
    await publish(2);
    final next = await lookup('A');
    disconnectAt = 'A/同一本书/数据/译文/ja/JA/C001.json';
    await expectLater(install(next), throwsA(isA<SocketException>()));
    expect(await read(a), '日本語 A/shared/r1');
    disconnectAt = null;
    await install(next);
    expect(await read(a), '日本語 A/shared/r2');
    final personal = File(p.join(dir(a).path, '读书笔记.txt'));
    await personal.writeAsString('我的改稿');
    await expectLater(install(next), throwsA(isA<GitSyncException>()));
    await expectLater(
      service.remove(dir(a), booksDir: books),
      throwsA(isA<GitSyncException>()),
    );
    expect(await personal.readAsString(), '我的改稿');
    // Only the fixture author deletes their own note; the product must refuse.
    await personal.delete();
    await service.remove(dir(a), booksDir: books);
    expect(
      (await store.listBooks()).map((v) => v.id),
      isNot(contains(a.localId)),
    );
    expect(await read(b), '日本語 B/shared/r1');
    await install(next);
    expect(await read(a), '日本語 A/shared/r2');
    expect((await store.loadAllProgress())[a.localId]?.blockId, 'C001-B0001');
    expect(requests.where((route) => route.contains('/未选择的书/')), isEmpty);
  });
}

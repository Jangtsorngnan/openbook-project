import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:archive/archive.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:openbook_mobile/data/local_storage.dart';
import 'package:openbook_mobile/data/openbook_parser.dart';
import 'package:openbook_mobile/models/reader_models.dart';
import 'package:openbook_mobile/services/git_sync_service.dart';
import 'package:path/path.dart' as p;

Uint8List _encodeZip(Map<String, String> entries) {
  final archive = Archive();
  for (final e in entries.entries) {
    final data = utf8.encode(e.value);
    archive.addFile(ArchiveFile(e.key, data.length, data));
  }
  return Uint8List.fromList(ZipEncoder().encode(archive));
}

void main() {
  const service = GitSyncService();
  late Directory tempRoot;
  late LocalStorage storage;

  setUp(() async {
    tempRoot = await Directory.systemTemp.createTemp('openbook_sync_test_');
    storage = LocalStorage(rootDir: tempRoot);
    await storage.ensureDirectories();
  });

  tearDown(() async {
    if (tempRoot.existsSync()) {
      await tempRoot.delete(recursive: true);
    }
  });

  test('resolves GitHub, Gitee, GitLab, SSH, and direct ZIP archive URLs', () {
    expect(
      GitSyncService.resolveArchiveUrl(
        'https://github.com/Jangtsorngnan/openbook-library',
        branch: 'main',
      ).toString(),
      'https://github.com/Jangtsorngnan/openbook-library/archive/refs/heads/main.zip',
    );

    expect(
      GitSyncService.resolveArchiveUrl(
        'git@github.com:Jangtsorngnan/openbook-library.git',
        branch: 'dev',
      ).toString(),
      'https://github.com/Jangtsorngnan/openbook-library/archive/refs/heads/dev.zip',
    );

    expect(
      GitSyncService.resolveArchiveUrl(
        'https://gitee.com/openbook/library',
        branch: 'master',
      ).toString(),
      'https://gitee.com/openbook/library/repository/archive/master.zip',
    );

    expect(
      GitSyncService.resolveArchiveUrl(
        'https://gitlab.com/team/docs/openbook-library',
        branch: 'main',
      ).toString(),
      'https://gitlab.com/team/docs/openbook-library/-/archive/main/openbook-library-main.zip',
    );

    expect(
      GitSyncService.resolveArchiveUrl(
        'https://example.org/releases/books-v2.zip',
      ).toString(),
      'https://example.org/releases/books-v2.zip',
    );
  });

  test('downloads, extracts, atomically updates books, and preserves reading progress', () async {
    // Save existing reading progress before sync.
    await storage.saveProgress(
      ReadingProgress(
        bookId: '理想国',
        chapterId: 'C001',
        edition: 'V1',
        pageIndex: 4,
        updatedAt: DateTime.utc(2026, 12, 22),
      ),
    );

    final zipV1 = _encodeZip(<String, String>{
      'openbook-library-main/理想国/数据/项目.json': jsonEncode(<String, dynamic>{
        'title': '理想国',
        'author': '柏拉图',
        'isbn': '978-7-100-01756-5',
        'edition': 'V1',
        'tags': <String>['哲学'],
      }),
      'openbook-library-main/理想国/数据/原文/C001.json': jsonEncode(<Map<String, dynamic>>[
        {'id': 'C001-B0001', 'kind': 'heading', 'level': 1, 'text': 'Book I'},
        {'id': 'C001-B0002', 'kind': 'paragraph', 'text': 'I went down yesterday to the Piraeus.'},
      ]),
      'openbook-library-main/理想国/数据/译文/zh/V1/C001.json': jsonEncode(<String, String>{
        'C001-B0001': '第一卷',
        'C001-B0002': '昨天我下到比雷埃夫斯港去。',
      }),
    });

    Uri? requestedUri;
    String? authHeader;
    final mockClient = MockClient((request) async {
      requestedUri = request.url;
      authHeader = request.headers['Authorization'];
      return http.Response.bytes(zipV1, 200);
    });

    const source = GitRepoSource(
      id: 'private-old',
      name: '旧私人书库',
      url: 'https://github.com/Jangtsorngnan/openbook-library',
      token: 'ghp_testtoken',
    );
    final stages = <SyncStage>[];

    final firstResult = await service.syncRepository(
      source,
      booksDir: storage.booksDir,
      client: mockClient,
      onProgress: (p) => stages.add(p.stage),
    );

    expect(
      requestedUri.toString(),
      'https://github.com/Jangtsorngnan/openbook-library/archive/refs/heads/main.zip',
    );
    expect(authHeader, 'Bearer ghp_testtoken');
    expect(firstResult.addedBooks, <String>['理想国']);
    expect(firstResult.updatedBooks, isEmpty);
    expect(stages, containsAll(<SyncStage>[SyncStage.downloading, SyncStage.extracting, SyncStage.applying, SyncStage.done]));

    final books = await storage.listBooks();
    expect(books.length, 1);
    expect(books.first.title, '理想国');
    expect(books.first.author, '柏拉图');

    // Syncing again reports update and retains user reading progress.
    final secondResult = await service.syncRepository(
      source,
      booksDir: storage.booksDir,
      client: mockClient,
    );
    expect(secondResult.addedBooks, isEmpty);
    expect(secondResult.updatedBooks, <String>['理想国']);

    final progressAfter = await storage.loadAllProgress();
    expect(progressAfter['理想国']?.pageIndex, 4);
  });

  test('new public preset downloads without sending a legacy token', () async {
    const old = GitRepoSource(
      id: 'default-openbook-library',
      name: 'OpenBook 官方书库',
      url: 'https://github.com/Jangtsorngnan/openbook-library',
      token: 'fake-old-token',
      lastBookCount: 1,
    );
    await storage.reposFile.writeAsString(jsonEncode([old.toJson()]));
    final locallyDownloaded = Directory(p.join(storage.booksDir.path, '私有书'));
    await locallyDownloaded.create(recursive: true);
    final sentinel = File(p.join(locallyDownloaded.path, 'private.txt'));
    await sentinel.writeAsString('keep local content');

    final sources = await storage.loadRepos();
    final public = sources.last;
    expect(sources.first.toJson(), old.toJson());
    final zip = _encodeZip({
      'openbook-public-library-main/星之彩/数据/项目.json': jsonEncode({
        'title': '星之彩',
        'author': '示例作者',
        'edition': 'V1',
      }),
      'openbook-public-library-main/星之彩/数据/原文/C001.json': jsonEncode([
        {'id': 'C001-B0001', 'kind': 'paragraph', 'text': 'demo'},
      ]),
      'openbook-public-library-main/星之彩/数据/译文/zh/V1/C001.json': jsonEncode({
        'C001-B0001': '示例',
      }),
    });
    final client = MockClient((request) async {
      expect(
        request.url.toString(),
        'https://github.com/Jangtsorngnan/openbook-public-library/archive/refs/heads/main.zip',
      );
      expect(
        request.headers.keys.map((key) => key.toLowerCase()),
        isNot(contains('authorization')),
      );
      expect(request.url.queryParameters.containsKey('access_token'), isFalse);
      return http.Response.bytes(zip, 200);
    });
    final result = await service.syncRepository(
      public,
      booksDir: storage.booksDir,
      client: client,
    );
    expect(result.addedBooks, ['星之彩']);
    expect(await sentinel.readAsString(), 'keep local content');
  });

  test('rejects zip-slip path traversal entries without modifying existing books', () async {
    // Seed an existing valid book first.
    final existingDir = Directory(p.join(storage.booksDir.path, '安全书'));
    await Directory(p.join(existingDir.path, '数据', '原文')).create(recursive: true);
    await File(p.join(existingDir.path, '数据', '原文', 'C001.json'))
        .writeAsString('[{"id":"C001-B0001","kind":"paragraph","text":"safe"}]');

    final evilZip = _encodeZip(<String, String>{
      '../../escape.txt': 'malicious',
    });

    await expectLater(
      service.extractAndApplyArchiveBytes(
        evilZip,
        booksDir: storage.booksDir,
        source: GitRepoSource.defaultPreset(),
      ),
      throwsA(isA<GitSyncException>()),
    );

    expect(
      const OpenBookParser().isValidBookDir(existingDir),
      isTrue,
    );
    expect(
      () => GitSyncService.validateZipEntryPath('/etc/passwd'),
      throwsA(isA<GitSyncException>()),
    );
    expect(
      () => GitSyncService.validateZipEntryPath(r'C:\Windows\evil.txt'),
      throwsA(isA<GitSyncException>()),
    );
  });
}

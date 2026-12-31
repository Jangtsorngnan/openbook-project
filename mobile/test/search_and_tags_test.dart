import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:openbook_mobile/data/local_storage.dart';
import 'package:openbook_mobile/models/book_models.dart';
import 'package:openbook_mobile/models/reader_models.dart';
import 'package:openbook_mobile/services/search_service.dart';
import 'package:path/path.dart' as p;

Future<void> _createBook(
  Directory booksDir, {
  required String folder,
  required String title,
  required String author,
  required String isbn,
  required List<String> tags,
  required List<Map<String, dynamic>> sourceBlocks,
  required Map<String, String> v1Map,
}) async {
  final dataDir = Directory(p.join(booksDir.path, folder, '数据'));
  await Directory(p.join(dataDir.path, '原文')).create(recursive: true);
  await Directory(p.join(dataDir.path, '译文/zh/V1')).create(recursive: true);

  await File(p.join(dataDir.path, '项目.json')).writeAsString(
    jsonEncode(<String, dynamic>{
      'title': title,
      'author': author,
      'isbn': isbn,
      'edition': 'V1',
      'start': 'C001',
      'tags': tags,
    }),
  );
  await File(p.join(dataDir.path, '原文', 'C001.json'))
      .writeAsString(jsonEncode(sourceBlocks));
  await File(p.join(dataDir.path, '译文/zh/V1', 'C001.json'))
      .writeAsString(jsonEncode(v1Map));
}

void main() {
  const searchService = SearchService();
  late Directory tempRoot;
  late LocalStorage storage;
  late List<BookSummary> books;

  setUp(() async {
    tempRoot = await Directory.systemTemp.createTemp('openbook_search_test_');
    storage = LocalStorage(rootDir: tempRoot);
    await storage.ensureDirectories();

    await _createBook(
      storage.booksDir,
      folder: '精神现象学',
      title: '精神现象学',
      author: 'G. W. F. 黑格尔',
      isbn: '978-7-100-12345-6',
      tags: <String>['哲学', '历史'],
      sourceBlocks: <Map<String, dynamic>>[
        {'id': 'C001-B0001', 'kind': 'heading', 'level': 1, 'text': 'Preface'},
        {
          'id': 'C001-B0002',
          'kind': 'paragraph',
          'text': 'Dialectics reveals the movement of consciousness.',
        },
      ],
      v1Map: <String, String>{
        'C001-B0001': '序言',
        'C001-B0002': '辩证法揭示了意识自身展开的运动。',
      },
    );

    await _createBook(
      storage.booksDir,
      folder: '密码学导论',
      title: '现代密码学导论',
      author: 'Jonathan Katz',
      isbn: '0-306-40615-X',
      tags: <String>['密码学', '数学'],
      sourceBlocks: <Map<String, dynamic>>[
        {
          'id': 'C001-B0001',
          'kind': 'heading',
          'level': 1,
          'text': 'Symmetric Encryption',
        },
        {
          'id': 'C001-B0002',
          'kind': 'paragraph',
          'text': 'Zero-knowledge proofs verify statements without revealing secrets.',
        },
      ],
      v1Map: <String, String>{
        'C001-B0001': '对称加密',
        'C001-B0002': '零知识证明可在不泄露秘密的前提下完成验证。',
      },
    );

    books = await storage.listBooks();
  });

  tearDown(() async {
    if (tempRoot.existsSync()) {
      await tempRoot.delete(recursive: true);
    }
  });

  test(
    'provides exact 10 preset tags, live counts, and multi-tag filtering',
    () {
      expect(kPresetTags.length, 10);
      expect(kPresetTags, <String>[
        '历史',
        '哲学',
        '文学',
        '人类学',
        '社会学',
        '数学',
        '密码学',
        '人工智能',
        '金融学',
        '经济学',
      ]);

      final counts = SearchService.countPresetTags(books);
      expect(counts['哲学'], 1);
      expect(counts['密码学'], 1);
      expect(counts['文学'], 0);

      expect(SearchService.filterByTags(books, <String>{'哲学'}).length, 1);
      expect(SearchService.filterByTags(books, <String>{'哲学', '历史'}).length, 1);
      expect(SearchService.filterByTags(books, <String>{'哲学', '密码学'}), isEmpty);
    },
  );

  test('normalizes ISBN-13 and ISBN-10 (with hyphens, spaces, prefixes, and trailing X)', () {
    expect(
      SearchService.normalizeIsbn('ISBN: 978-7-100-12345-6'),
      '9787100123456',
    );
    expect(SearchService.normalizeIsbn('urn:isbn:0-306-40615-x'), '030640615X');

    for (final q in const <String>[
      '978-7-100-12345-6',
      '9787100123456',
      'ISBN: 978 7 100 12345 6',
    ]) {
      final hits = searchService.searchExact(
        books: books,
        query: q,
        field: ExactSearchField.isbn,
      );
      expect(hits.length, 1, reason: 'Expected match for ISBN query: $q');
      expect(hits.first.book.title, '精神现象学');
      expect(hits.first.matchedFields, contains(ExactSearchField.isbn));
    }

    final isbn10Hits = searchService.searchExact(
      books: books,
      query: '030640615x',
      field: ExactSearchField.isbn,
    );
    expect(isbn10Hits.length, 1);
    expect(isbn10Hits.first.book.title, '现代密码学导论');
  });

  test('exact search covers title, author, bilingual content, field isolation, and tags', () {
    final titleHits = searchService.searchExact(
      books: books,
      query: '精神现象学',
      field: ExactSearchField.title,
    );
    expect(titleHits.length, 1);
    expect(titleHits.first.matchedFields, contains(ExactSearchField.title));

    final authorHits = searchService.searchExact(
      books: books,
      query: '黑格尔',
      field: ExactSearchField.author,
    );
    expect(authorHits.length, 1);
    expect(authorHits.first.book.title, '精神现象学');

    // Author query should not match content-only words.
    final isolatedAuthor = searchService.searchExact(
      books: books,
      query: '辩证法',
      field: ExactSearchField.author,
    );
    expect(isolatedAuthor, isEmpty);

    // Content search matches both Chinese translation and English source text.
    final zhContent = searchService.searchExact(
      books: books,
      query: '辩证法',
      field: ExactSearchField.content,
    );
    expect(zhContent.length, 1);
    expect(zhContent.first.chapterId, 'C001');
    expect(zhContent.first.blockId, 'C001-B0002');
    expect(zhContent.first.snippet, contains('辩证法'));

    final enContent = searchService.searchExact(
      books: books,
      query: 'Zero-knowledge',
      field: ExactSearchField.content,
    );
    expect(enContent.length, 1);
    expect(enContent.first.book.title, '现代密码学导论');

    // Combined tag + exact search.
    final tagged = searchService.searchExact(
      books: books,
      query: '零知识证明',
      selectedTags: <String>{'哲学'},
    );
    expect(tagged, isEmpty);
  });

  test('metadata query includes tags without scanning book paragraphs', () {
    final metadata = searchService.searchExact(
      books: books,
      query: '辩证法',
      field: ExactSearchField.metadata,
    );
    expect(metadata, isEmpty);
    final tag = searchService.searchExact(
      books: books,
      query: '哲学',
      field: ExactSearchField.metadata,
    );
    expect(tag.single.book.title, '精神现象学');
    expect(tag.single.matchedFields, contains(ExactSearchField.tag));
    expect(
      searchService.searchExact(
        books: books,
        query: '辩证法',
        field: ExactSearchField.content,
      ),
      isNotEmpty,
    );
  });

  test('optional remote semantic search calls /api/search?mode=semantic and maps local books', () async {
    Uri? called;
    final mockClient = MockClient((request) async {
      called = request.url;
      return http.Response(
        jsonEncode(<String, dynamic>{
          'hits': <Map<String, dynamic>>[
            {
              'book_key': '精神现象学',
              'title': '精神现象学',
              'author': 'G. W. F. 黑格尔',
              'chapter_id': 'C001',
              'chapter_title': '序言',
              'block_id': 'C001-B0002',
              'snippet': '辩证法揭示了意识自身展开的运动。',
              'score': 0.91,
              'tags': <String>['哲学'],
            },
          ],
        }),
        200,
        headers: const <String, String>{
          'content-type': 'application/json; charset=utf-8',
        },
      );
    });

    final hits = await searchService.searchSemanticRemote(
      serverBaseUrl: 'http://192.168.1.10:8787',
      query: '意识的辩证发展',
      selectedTags: <String>{'哲学'},
      localBooks: books,
      client: mockClient,
    );

    expect(called?.path, '/api/search');
    expect(called?.queryParameters['mode'], 'semantic');
    expect(called?.queryParameters['q'], '意识的辩证发展');
    expect(called?.queryParameters['tags'], '哲学');
    expect(hits.length, 1);
    expect(hits.first.percentScore, 91);
    expect(hits.first.localBook?.title, '精神现象学');
  });
}

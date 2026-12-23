import 'dart:convert';

import 'package:http/http.dart' as http;

import '../data/openbook_parser.dart';
import '../models/book_models.dart';
import '../models/reader_models.dart';

/// 离线精确搜索（书名 / 作者 / ISBN 归一化 / 双语正文直达）与可选远程语义向量搜索。
class SearchService {
  const SearchService({this.parser = const OpenBookParser()});

  final OpenBookParser parser;

  /// 归一化 ISBN：忽略 `ISBN:` / `ISBN-10:` / `ISBN-13:` / `urn:isbn:` 前缀、连字符与空格，保留数字与末尾 `X`。
  static String normalizeIsbn(String raw) {
    var cleaned = raw.trim().toUpperCase();
    cleaned = cleaned.replaceFirst(
      RegExp(r'^(URN:ISBN:|ISBN-13:|ISBN-10:|ISBN:)\s*'),
      '',
    );
    return cleaned.replaceAll(RegExp(r'[^0-9X]'), '');
  }

  /// 按选中的预设标签筛选书目（多选时需同时满足全部已选标签）。
  static List<BookSummary> filterByTags(
    List<BookSummary> books,
    Set<String> selectedTags,
  ) {
    if (selectedTags.isEmpty) return books;
    return books
        .where((book) => selectedTags.every((tag) => book.tags.contains(tag)))
        .toList();
  }

  /// 统计 10 类预设标签各自对应的书目数量。
  static Map<String, int> countPresetTags(List<BookSummary> books) {
    final counts = <String, int>{for (final tag in kPresetTags) tag: 0};
    for (final book in books) {
      for (final tag in book.tags) {
        if (counts.containsKey(tag)) {
          counts[tag] = counts[tag]! + 1;
        }
      }
    }
    return counts;
  }

  /// 零网络离线精确检索，按优先级「ISBN > 书名 > 作者 > 正文」排序返回结果。
  List<ExactSearchHit> searchExact({
    required List<BookSummary> books,
    required String query,
    ExactSearchField field = ExactSearchField.all,
    Set<String> selectedTags = const <String>{},
    int maxContentHitsPerBook = 3,
  }) {
    final trimmed = query.trim();
    if (trimmed.isEmpty) return const <ExactSearchHit>[];

    final candidates = filterByTags(books, selectedTags);
    final tokens = trimmed
        .toLowerCase()
        .split(RegExp(r'\s+'))
        .where((t) => t.isNotEmpty)
        .toList();
    final normalizedIsbnQuery = normalizeIsbn(trimmed);

    final results = <ExactSearchHit>[];
    final includeMetadata =
        field == ExactSearchField.all || field == ExactSearchField.metadata;

    for (final book in candidates) {
      final matchedMetaFields = <ExactSearchField>{};
      var metaPriority = 0;

      if ((includeMetadata || field == ExactSearchField.isbn) &&
          normalizedIsbnQuery.isNotEmpty &&
          book.isbn.isNotEmpty) {
        final bookIsbn = normalizeIsbn(book.isbn);
        if (bookIsbn.isNotEmpty && bookIsbn.contains(normalizedIsbnQuery)) {
          matchedMetaFields.add(ExactSearchField.isbn);
          metaPriority += bookIsbn == normalizedIsbnQuery ? 500 : 400;
        }
      }

      if (includeMetadata || field == ExactSearchField.title) {
        if (_matchesAllTokens(book.title, tokens)) {
          matchedMetaFields.add(ExactSearchField.title);
          metaPriority += 300;
        }
      }

      if (includeMetadata || field == ExactSearchField.author) {
        if (book.author.isNotEmpty && _matchesAllTokens(book.author, tokens)) {
          matchedMetaFields.add(ExactSearchField.author);
          metaPriority += 200;
        }
      }

      if ((includeMetadata || field == ExactSearchField.tag) &&
          _matchesAllTokens(book.tags.join(' '), tokens)) {
        matchedMetaFields.add(ExactSearchField.tag);
        metaPriority += 150;
      }

      final contentHits = <ExactSearchHit>[];
      if (field == ExactSearchField.all || field == ExactSearchField.content) {
        for (final chapterId in book.chapterIds) {
          if (contentHits.length >= maxContentHitsPerBook) break;
          final chapter = parser.loadChapter(book, chapterId);

          // Match chapter title first if applicable.
          if (_matchesAllTokens(chapter.title, tokens)) {
            contentHits.add(
              ExactSearchHit(
                book: book,
                matchedFields: <ExactSearchField>{
                  ...matchedMetaFields,
                  ExactSearchField.content,
                },
                chapterId: chapter.id,
                chapterTitle: chapter.title,
                blockId: chapter.blocks.isNotEmpty
                    ? chapter.blocks.first.id
                    : null,
                snippet: _buildSnippet(chapter.title, tokens),
                query: trimmed,
                priority: metaPriority + 120,
              ),
            );
            if (contentHits.length >= maxContentHitsPerBook) break;
          }

          for (final block in chapter.blocks) {
            if (contentHits.length >= maxContentHitsPerBook) break;
            String? matchedText;
            if (block.hasTranslation &&
                _matchesAllTokens(block.translatedText!, tokens)) {
              matchedText = block.translatedText!;
            } else if (_matchesAllTokens(block.sourceText, tokens)) {
              matchedText = block.sourceText;
            } else if (block.hasTranslation &&
                _matchesAllTokens(block.searchableText, tokens)) {
              matchedText = block.searchableText;
            }

            if (matchedText != null) {
              contentHits.add(
                ExactSearchHit(
                  book: book,
                  matchedFields: <ExactSearchField>{
                    ...matchedMetaFields,
                    ExactSearchField.content,
                  },
                  chapterId: chapter.id,
                  chapterTitle: chapter.title,
                  blockId: block.id,
                  snippet: _buildSnippet(matchedText, tokens),
                  query: trimmed,
                  priority: metaPriority + 100,
                ),
              );
            }
          }
        }
      }

      if (contentHits.isNotEmpty) {
        results.addAll(contentHits);
      } else if (matchedMetaFields.isNotEmpty) {
        results.add(
          ExactSearchHit(
            book: book,
            matchedFields: matchedMetaFields,
            chapterId: book.startChapter,
            query: trimmed,
            priority: metaPriority,
          ),
        );
      }
    }

    results.sort((a, b) {
      final pCmp = b.priority.compareTo(a.priority);
      if (pCmp != 0) return pCmp;
      return a.book.title.compareTo(b.book.title);
    });
    return results;
  }

  /// 调用可选局域网或云端 OpenBook Rust 服务器执行语义向量检索（`/api/search?mode=semantic`）。
  Future<List<SemanticSearchHit>> searchSemanticRemote({
    required String serverBaseUrl,
    required String query,
    Set<String> selectedTags = const <String>{},
    List<BookSummary> localBooks = const <BookSummary>[],
    http.Client? client,
  }) async {
    final trimmedBase = serverBaseUrl.trim().replaceAll(RegExp(r'/+$'), '');
    if (trimmedBase.isEmpty) {
      throw const FormatException('尚未配置 OpenBook 语义检索服务器地址');
    }
    final trimmedQuery = query.trim();
    if (trimmedQuery.isEmpty) return const <SemanticSearchHit>[];

    final parsedBase = Uri.tryParse(trimmedBase);
    if (parsedBase == null || parsedBase.host.isEmpty) {
      throw FormatException('无效的服务器地址：$serverBaseUrl');
    }

    final queryParams = <String, String>{'mode': 'semantic', 'q': trimmedQuery};
    if (selectedTags.isNotEmpty) {
      queryParams['tags'] = selectedTags.join(',');
    }

    final endpoint = parsedBase.replace(
      path: '${parsedBase.path}/api/search',
      queryParameters: queryParams,
    );

    final ownClient = client == null;
    final httpClient = client ?? http.Client();
    try {
      final response = await httpClient
          .get(
            endpoint,
            headers: const <String, String>{'Accept': 'application/json'},
          )
          .timeout(const Duration(seconds: 12));

      if (response.statusCode < 200 || response.statusCode >= 300) {
        throw HttpExceptionWithStatus(
          '语义检索服务器返回 HTTP ${response.statusCode}',
          response.statusCode,
        );
      }

      final decoded = jsonDecode(utf8.decode(response.bodyBytes));
      final rawItems = _extractHitList(decoded);
      final hits = <SemanticSearchHit>[];

      for (final item in rawItems) {
        if (item is! Map) continue;
        final map = item.map((k, v) => MapEntry(k.toString(), v));
        final bookKey = (map['book_key'] ?? map['bookKey'] ?? map['key'] ?? '')
            .toString();
        final bookTitle =
            (map['title'] ?? map['book_title'] ?? map['bookTitle'] ?? bookKey)
                .toString();
        final author = (map['author'] ?? '').toString();
        final chapterId =
            (map['chapter_id'] ?? map['chapterId'] ?? map['chapter'])
                ?.toString();
        final chapterTitle = (map['chapter_title'] ?? map['chapterTitle'])
            ?.toString();
        final blockId = (map['block_id'] ?? map['blockId'] ?? map['block'])
            ?.toString();
        final snippet = (map['snippet'] ?? map['text'] ?? map['excerpt'] ?? '')
            .toString();
        final rawScore =
            (map['score'] ?? map['similarity'] as num? ?? 0.0) as num;
        final score = rawScore > 1.0
            ? (rawScore.toDouble() / 100.0).clamp(0.0, 1.0)
            : rawScore.toDouble().clamp(0.0, 1.0);
        final rawTags = map['public_tags'] ?? map['tags'];
        final tags = rawTags is List
            ? rawTags.map((e) => e.toString()).toList()
            : const <String>[];

        BookSummary? matchedLocal;
        for (final local in localBooks) {
          if (local.id == bookKey || local.title == bookTitle) {
            matchedLocal = local;
            break;
          }
        }

        hits.add(
          SemanticSearchHit(
            bookKey: bookKey,
            bookTitle: bookTitle,
            author: author,
            tags: tags,
            chapterId: chapterId,
            chapterTitle: chapterTitle,
            blockId: blockId,
            snippet: snippet,
            score: score,
            localBook: matchedLocal,
          ),
        );
      }

      hits.sort((a, b) => b.score.compareTo(a.score));
      return hits;
    } finally {
      if (ownClient) {
        httpClient.close();
      }
    }
  }

  /// 检查远端 OpenBook Rust 服务器连通性与语义索引状态。
  Future<String> testRemoteServer(
    String serverBaseUrl, {
    http.Client? client,
  }) async {
    final trimmedBase = serverBaseUrl.trim().replaceAll(RegExp(r'/+$'), '');
    final parsed = Uri.tryParse(trimmedBase);
    if (parsed == null || parsed.host.isEmpty) {
      throw FormatException('服务器地址格式无效：$serverBaseUrl');
    }

    final ownClient = client == null;
    final httpClient = client ?? http.Client();
    try {
      final statusUri = parsed.replace(
        path: '${parsed.path}/api/search/status',
      );
      final response = await httpClient
          .get(
            statusUri,
            headers: const <String, String>{'Accept': 'application/json'},
          )
          .timeout(const Duration(seconds: 8));
      if (response.statusCode >= 200 && response.statusCode < 300) {
        final body = utf8.decode(response.bodyBytes);
        try {
          final json = jsonDecode(body);
          if (json is Map) {
            final ready = json['ready'] ?? json['status'] ?? '在线';
            final chunks = json['chunks'] ?? json['total_chunks'];
            if (chunks != null) {
              return '连接成功（状态：$ready，已索引 $chunks 块）';
            }
            return '连接成功（状态：$ready）';
          }
        } catch (_) {
          return '连接成功（HTTP ${response.statusCode}）';
        }
      }
      throw HttpExceptionWithStatus(
        '服务器返回 HTTP ${response.statusCode}',
        response.statusCode,
      );
    } finally {
      if (ownClient) {
        httpClient.close();
      }
    }
  }

  List<dynamic> _extractHitList(dynamic decoded) {
    if (decoded is List) return decoded;
    if (decoded is Map) {
      for (final key in const <String>['hits', 'results', 'items', 'matches']) {
        final value = decoded[key];
        if (value is List) return value;
      }
    }
    return const <dynamic>[];
  }

  bool _matchesAllTokens(String text, List<String> tokens) {
    final lower = text.toLowerCase();
    for (final token in tokens) {
      if (!lower.contains(token)) return false;
    }
    return true;
  }

  String _buildSnippet(String text, List<String> tokens) {
    final singleLine = text.replaceAll(RegExp(r'\s+'), ' ').trim();
    if (singleLine.length <= 120) return singleLine;
    final lower = singleLine.toLowerCase();
    var matchIndex = 0;
    for (final token in tokens) {
      final idx = lower.indexOf(token);
      if (idx >= 0) {
        matchIndex = idx;
        break;
      }
    }
    final start = (matchIndex - 32).clamp(0, singleLine.length);
    final end = (start + 116).clamp(0, singleLine.length);
    final prefix = start > 0 ? '…' : '';
    final suffix = end < singleLine.length ? '…' : '';
    return '$prefix${singleLine.substring(start, end)}$suffix';
  }
}

class HttpExceptionWithStatus implements Exception {
  const HttpExceptionWithStatus(this.message, this.statusCode);

  final String message;
  final int statusCode;

  @override
  String toString() => message;
}

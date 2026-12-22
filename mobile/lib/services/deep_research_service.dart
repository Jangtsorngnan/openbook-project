import 'dart:convert';

import 'package:http/http.dart' as http;

import '../data/openbook_parser.dart';
import '../models/ai_config.dart';
import '../models/book_models.dart';
import 'ai_companion_service.dart';
import 'search_service.dart';

class _ResearchEvidence {
  const _ResearchEvidence({
    required this.sourceLabel,
    required this.citation,
    required this.text,
  });

  final String sourceLabel;
  final String citation;
  final String text;
}

/// NotebookLM 风格多阶段深度研究服务：
/// 1. 拆解子问题 -> 2. 多轮跨章检索精读 -> 3. 缺口补充检索 -> 4. 生成带可点击引用的结构化研究报告。
class DeepResearchService {
  const DeepResearchService({
    this.parser = const OpenBookParser(),
    this.searchService = const SearchService(),
    this.aiService = const AiCompanionService(),
  });

  final OpenBookParser parser;
  final SearchService searchService;
  final AiCompanionService aiService;

  Future<DeepResearchReport> runResearch({
    required AiConfig config,
    required String topic,
    required DeepResearchTemplate template,
    required List<BookSummary> selectedBooks,
    List<UserDocumentAttachment> attachments = const <UserDocumentAttachment>[],
    bool allowWebSearch = false,
    String semanticServerUrl = '',
    void Function(DeepResearchProgress progress)? onProgress,
    http.Client? client,
  }) async {
    if (!config.isModelConfigured) {
      throw const AiServiceException('请先在「API 设置」中配置模型 API Key 后再启动深度研究');
    }
    if (selectedBooks.isEmpty && attachments.isEmpty) {
      throw const AiServiceException('请至少选择一本本地书籍或附加一份本地文档作为研究来源');
    }
    final cleanTopic = topic.trim().isEmpty ? template.label : topic.trim();

    final ownClient = client == null;
    final httpClient = client ?? http.Client();
    final completed = <DeepResearchStage>{};

    try {
      // === Stage 1: 拆解子问题 ===
      onProgress?.call(
        DeepResearchProgress(
          currentStage: DeepResearchStage.decompose,
          completedStages: Set<DeepResearchStage>.from(completed),
          statusMessage: '正在根据研究模板「${template.label}」拆解核心子问题与检索词…',
        ),
      );

      final plan = await _stageDecompose(
        config: config,
        topic: cleanTopic,
        template: template,
        selectedBooks: selectedBooks,
        attachments: attachments,
        client: httpClient,
      );
      completed.add(DeepResearchStage.decompose);

      // === Stage 2: 多轮跨章检索精读 ===
      onProgress?.call(
        DeepResearchProgress(
          currentStage: DeepResearchStage.retrieveAndRead,
          completedStages: Set<DeepResearchStage>.from(completed),
          subQuestions: plan.subQuestions,
          statusMessage:
              '已拆解 ${plan.subQuestions.length} 个子问题，正在多轮跨章检索并精读双语原文…',
        ),
      );

      final evidence = <_ResearchEvidence>[];
      final seenKeys = <String>{};

      await _collectEvidenceForQueries(
        queries: <String>[...plan.keywords, ...plan.subQuestions, cleanTopic],
        selectedBooks: selectedBooks,
        attachments: attachments,
        config: config,
        allowWebSearch: allowWebSearch,
        semanticServerUrl: semanticServerUrl,
        client: httpClient,
        evidenceOut: evidence,
        seenKeys: seenKeys,
        maxTotalEvidence: 16,
      );

      // Ensure at least opening passages from selected books are read when literal keywords miss.
      if (evidence.isEmpty && selectedBooks.isNotEmpty) {
        for (final book in selectedBooks.take(3)) {
          final chapter = parser.loadChapter(book, book.startChapter);
          for (final block in chapter.blocks.take(4)) {
            final key = '${book.id}|${block.id}';
            if (seenKeys.add(key)) {
              evidence.add(
                _ResearchEvidence(
                  sourceLabel: '《${book.title}》${chapter.title}',
                  citation: '[${book.title} · ${block.id}]',
                  text:
                      '译文：${block.displayTranslation}\n原文：${block.sourceText}',
                ),
              );
            }
          }
        }
      }
      completed.add(DeepResearchStage.retrieveAndRead);

      // === Stage 3: 缺口补充检索 ===
      onProgress?.call(
        DeepResearchProgress(
          currentStage: DeepResearchStage.gapFill,
          completedStages: Set<DeepResearchStage>.from(completed),
          subQuestions: plan.subQuestions,
          evidenceCount: evidence.length,
          statusMessage: '已收集 ${evidence.length} 条一手证据，正在检查论证缺口并补充检索…',
        ),
      );

      final followUpQueries = await _stageIdentifyGaps(
        config: config,
        topic: cleanTopic,
        subQuestions: plan.subQuestions,
        evidence: evidence,
        client: httpClient,
      );
      if (followUpQueries.isNotEmpty) {
        await _collectEvidenceForQueries(
          queries: followUpQueries,
          selectedBooks: selectedBooks,
          attachments: attachments,
          config: config,
          allowWebSearch: allowWebSearch,
          semanticServerUrl: semanticServerUrl,
          client: httpClient,
          evidenceOut: evidence,
          seenKeys: seenKeys,
          maxTotalEvidence: 22,
        );
      }
      completed.add(DeepResearchStage.gapFill);

      // === Stage 4: 生成结构化研究报告 ===
      onProgress?.call(
        DeepResearchProgress(
          currentStage: DeepResearchStage.synthesize,
          completedStages: Set<DeepResearchStage>.from(completed),
          subQuestions: plan.subQuestions,
          evidenceCount: evidence.length,
          statusMessage: '正在综合 ${evidence.length} 条证据撰写带段号引用的结构化研究报告…',
        ),
      );

      final reportMarkdown = await _stageSynthesizeReport(
        config: config,
        topic: cleanTopic,
        template: template,
        subQuestions: plan.subQuestions,
        selectedBooks: selectedBooks,
        attachments: attachments,
        evidence: evidence,
        allowWebSearch: allowWebSearch,
        client: httpClient,
      );
      completed.add(DeepResearchStage.synthesize);

      final citations = aiService.extractCitations(
        reportMarkdown,
        selectedBooks,
        currentBook: selectedBooks.isNotEmpty ? selectedBooks.first : null,
      );

      onProgress?.call(
        DeepResearchProgress(
          currentStage: DeepResearchStage.synthesize,
          completedStages: Set<DeepResearchStage>.from(completed),
          subQuestions: plan.subQuestions,
          evidenceCount: evidence.length,
          statusMessage: '深度研究报告已生成（共 ${citations.length} 处可点击书页引用）',
        ),
      );

      return DeepResearchReport(
        topic: cleanTopic,
        template: template,
        sourceTitles: <String>[
          ...selectedBooks.map((b) => '《${b.title}》'),
          ...attachments.map((a) => a.fileName),
        ],
        subQuestions: plan.subQuestions,
        markdown: reportMarkdown,
        citations: citations,
        evidenceCount: evidence.length,
        createdAt: DateTime.now(),
      );
    } finally {
      if (ownClient) httpClient.close();
    }
  }

  Future<({List<String> subQuestions, List<String> keywords})> _stageDecompose({
    required AiConfig config,
    required String topic,
    required DeepResearchTemplate template,
    required List<BookSummary> selectedBooks,
    required List<UserDocumentAttachment> attachments,
    required http.Client client,
  }) async {
    final sourceSummary = <String>[
      ...selectedBooks.map((b) => '《${b.title}》（${b.author}）'),
      ...attachments.map((a) => '参考文档「${a.fileName}」'),
    ].join('、');

    final reply = await _callChat(
      config: config,
      client: client,
      enableWebSearch: false,
      messages: <Map<String, String>>[
        <String, String>{
          'role': 'system',
          'content':
              '你是研究规划助手。请严格输出 JSON：{"sub_questions":["..."],"keywords":["..."]}，'
                  '拆解 3-4 个高质量子问题和 4-6 个便于书内精确检索的中文/英文核心关键词。',
        },
        <String, String>{
          'role': 'user',
          'content':
              '研究主题：$topic\n研究模板：${template.label}（${template.promptHint}）\n研究来源：$sourceSummary',
        },
      ],
    );

    final parsed = _tryParseJsonMap(reply);
    final subQuestions = _extractStringList(parsed?['sub_questions']);
    final keywords = _extractStringList(parsed?['keywords']);

    return (
      subQuestions: subQuestions.isNotEmpty
          ? subQuestions.take(5).toList()
          : <String>[
              '$topic 在所选文本中的核心定义与语境',
              '$topic 的关键论证脉络与原文依据',
              '$topic 在不同章节或资料中的呼应与差异',
            ],
      keywords:
          keywords.isNotEmpty ? keywords.take(8).toList() : <String>[topic],
    );
  }

  Future<List<String>> _stageIdentifyGaps({
    required AiConfig config,
    required String topic,
    required List<String> subQuestions,
    required List<_ResearchEvidence> evidence,
    required http.Client client,
  }) async {
    final evidenceDigest = evidence
        .take(12)
        .map((e) => '- ${e.citation}: ${_truncate(e.text, 140)}')
        .join('\n');

    final reply = await _callChat(
      config: config,
      client: client,
      enableWebSearch: false,
      messages: <Map<String, String>>[
        <String, String>{
          'role': 'system',
          'content':
              '你是研究审稿助手。请检查现有证据是否覆盖全部子问题，输出 JSON：{"follow_up_queries":["..."]}（如已充分则输出空数组，最多 3 个补充检索词）。',
        },
        <String, String>{
          'role': 'user',
          'content':
              '主题：$topic\n子问题：\n${subQuestions.map((q) => "- $q").join("\n")}\n\n已有证据（${evidence.length} 条）：\n$evidenceDigest',
        },
      ],
    );

    final parsed = _tryParseJsonMap(reply);
    return _extractStringList(parsed?['follow_up_queries']).take(3).toList();
  }

  Future<String> _stageSynthesizeReport({
    required AiConfig config,
    required String topic,
    required DeepResearchTemplate template,
    required List<String> subQuestions,
    required List<BookSummary> selectedBooks,
    required List<UserDocumentAttachment> attachments,
    required List<_ResearchEvidence> evidence,
    required bool allowWebSearch,
    required http.Client client,
  }) async {
    final evidenceText = evidence
        .map((e) => '### ${e.sourceLabel} ${e.citation}\n${e.text}')
        .join('\n\n');

    return _callChat(
      config: config,
      client: client,
      enableWebSearch: allowWebSearch,
      messages: <Map<String, String>>[
        <String, String>{
          'role': 'system',
          'content':
              '你是 OpenBook NotebookLM 风格深度研究撰写专家。请基于提供的一手双语证据与参考文档，'
                  '输出结构清晰的中文 Markdown 研究报告（含 # 标题、## 核心摘要、按子问题展开的 ## 分节分析、'
                  '必要时的原文/译文术语对照与 ## 结论）。'
                  '每处引述原书论据时务必原样附带 `[书名 · 段落ID]` 格式引用（例如 `[山谷来信 · C001-B0002]`），以便读者点击直达书页。',
        },
        <String, String>{
          'role': 'user',
          'content':
              '研究主题：$topic\n模板：${template.label}（${template.promptHint}）\n'
                  '子问题：\n${subQuestions.map((q) => "- $q").join("\n")}\n\n'
                  '--- 已检索精读的一手证据（共 ${evidence.length} 条） ---\n$evidenceText',
        },
      ],
    );
  }

  Future<void> _collectEvidenceForQueries({
    required List<String> queries,
    required List<BookSummary> selectedBooks,
    required List<UserDocumentAttachment> attachments,
    required AiConfig config,
    required bool allowWebSearch,
    required String semanticServerUrl,
    required http.Client client,
    required List<_ResearchEvidence> evidenceOut,
    required Set<String> seenKeys,
    required int maxTotalEvidence,
  }) async {
    for (final rawQuery in queries) {
      if (evidenceOut.length >= maxTotalEvidence) break;
      final q = rawQuery.trim();
      if (q.isEmpty) continue;

      // 1. Local offline exact search across selected books + full bilingual block reading.
      final hits = searchService.searchExact(
        books: selectedBooks,
        query: q,
        maxContentHitsPerBook: 2,
      );
      for (final hit in hits) {
        if (evidenceOut.length >= maxTotalEvidence) break;
        final chapterId = hit.chapterId ?? hit.book.startChapter;
        final chapter = parser.loadChapter(hit.book, chapterId);
        TextBlock? target;
        if (hit.blockId != null) {
          target = chapter.blocks
              .where((b) => b.id == hit.blockId)
              .firstOrNull;
        }
        target ??= chapter.blocks.isNotEmpty ? chapter.blocks.first : null;
        if (target == null) continue;

        final key = '${hit.book.id}|${target.id}';
        if (seenKeys.add(key)) {
          evidenceOut.add(
            _ResearchEvidence(
              sourceLabel: '《${hit.book.title}》${chapter.title}',
              citation: '[${hit.book.title} · ${target.id}]',
              text:
                  '译文：${target.displayTranslation}\n原文：${target.sourceText}',
            ),
          );
        }
      }

      // 2. Optional remote semantic search if configured.
      if (semanticServerUrl.trim().isNotEmpty &&
          evidenceOut.length < maxTotalEvidence) {
        try {
          final semHits = await searchService.searchSemanticRemote(
            serverBaseUrl: semanticServerUrl,
            query: q,
            localBooks: selectedBooks,
            client: client,
          );
          for (final s in semHits.take(2)) {
            if (evidenceOut.length >= maxTotalEvidence) break;
            final key = 'sem|${s.bookKey}|${s.blockId ?? s.chapterId ?? ""}';
            if (seenKeys.add(key)) {
              evidenceOut.add(
                _ResearchEvidence(
                  sourceLabel: '《${s.bookTitle}》${s.chapterTitle ?? ""}',
                  citation:
                      '[${s.bookTitle} · ${s.blockId ?? s.chapterId ?? "C001"}]',
                  text: s.snippet,
                ),
              );
            }
          }
        } catch (_) {
          // Offline-first fallback.
        }
      }

      // 3. Search uploaded .docx / .pdf / .txt / .md attachments.
      for (final att in attachments) {
        if (evidenceOut.length >= maxTotalEvidence) break;
        final paras = att.extractedText
            .split(RegExp(r'\n{2,}'))
            .map((p) => p.trim())
            .where((p) => p.isNotEmpty)
            .toList();
        final lowerQ = q.toLowerCase();
        var matched = false;
        for (var i = 0; i < paras.length; i++) {
          if (paras[i].toLowerCase().contains(lowerQ)) {
            final key = 'att|${att.id}|$i';
            if (seenKeys.add(key)) {
              evidenceOut.add(
                _ResearchEvidence(
                  sourceLabel: '参考文档「${att.fileName}」',
                  citation: '(文档：${att.fileName})',
                  text: _truncate(paras[i], 600),
                ),
              );
            }
            matched = true;
            break;
          }
        }
        // Always include opening excerpt from each uploaded attachment once so it's never ignored.
        if (!matched && paras.isNotEmpty) {
          final key = 'att|${att.id}|0';
          if (seenKeys.add(key)) {
            evidenceOut.add(
              _ResearchEvidence(
                sourceLabel: '参考文档「${att.fileName}」',
                citation: '(文档：${att.fileName})',
                text: _truncate(paras.take(2).join('\n'), 600),
              ),
            );
          }
        }
      }

      // 4. Optional external web search ONLY if user filled a Search API Key.
      if (allowWebSearch &&
          config.isExternalSearchEnabled &&
          evidenceOut.length < maxTotalEvidence) {
        try {
          final webHits = await aiService.runExternalWebSearch(
            config: config,
            query: q,
            maxResults: 2,
            client: client,
          );
          for (final w in webHits) {
            final url = w['url'] ?? '';
            if (seenKeys.add('web|$url')) {
              evidenceOut.add(
                _ResearchEvidence(
                  sourceLabel: '联网参考：${w['title'] ?? url}',
                  citation: '($url)',
                  text: _truncate(w['snippet'] ?? '', 400),
                ),
              );
            }
          }
        } catch (_) {
          // Do not abort local research if optional external search fails.
        }
      }
    }
  }

  Future<String> _callChat({
    required AiConfig config,
    required http.Client client,
    required List<Map<String, String>> messages,
    required bool enableWebSearch,
  }) async {
    final payload = config.applyNativeWebSearch(
      <String, dynamic>{
        'model': config.model.trim(),
        'messages': messages,
        'temperature': 0.3,
      },
      enableWebSearch: enableWebSearch,
    );

    final response = await client
        .post(
          Uri.parse(config.normalizedChatEndpoint),
          headers: <String, String>{
            'Content-Type': 'application/json',
            'Authorization': 'Bearer ${config.apiKey.trim()}',
          },
          body: jsonEncode(payload),
        )
        .timeout(const Duration(seconds: 60));

    if (response.statusCode < 200 || response.statusCode >= 300) {
      throw AiServiceException(
        '深度研究请求失败（HTTP ${response.statusCode}）',
      );
    }

    final decoded = jsonDecode(utf8.decode(response.bodyBytes));
    if (decoded is Map &&
        decoded['choices'] is List &&
        (decoded['choices'] as List).isNotEmpty) {
      final first = (decoded['choices'] as List).first;
      if (first is Map && first['message'] is Map) {
        return ((first['message'] as Map)['content'] ?? '').toString().trim();
      }
    }
    return '';
  }

  Map<String, dynamic>? _tryParseJsonMap(String raw) {
    final match = RegExp(r'\{[\s\S]*\}').firstMatch(raw);
    if (match == null) return null;
    try {
      final decoded = jsonDecode(match.group(0)!);
      if (decoded is Map) {
        return decoded.map((k, v) => MapEntry(k.toString(), v));
      }
    } catch (_) {
      return null;
    }
    return null;
  }

  List<String> _extractStringList(dynamic raw) {
    if (raw is! List) return const <String>[];
    return raw
        .map((e) => e.toString().trim())
        .where((s) => s.isNotEmpty)
        .toList();
  }

  String _truncate(String s, int maxLen) {
    final clean = s.replaceAll(RegExp(r'\s+'), ' ').trim();
    return clean.length <= maxLen ? clean : '${clean.substring(0, maxLen)}…';
  }
}

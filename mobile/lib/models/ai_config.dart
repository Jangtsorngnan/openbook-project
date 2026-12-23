import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:shared_preferences/shared_preferences.dart';

enum AiProviderPreset {
  deepseek,
  openai,
  qwen,
  kimi,
  siliconflow,
  openrouter,
  custom,
}

extension AiProviderPresetInfo on AiProviderPreset {
  String get label {
    switch (this) {
      case AiProviderPreset.deepseek:
        return 'DeepSeek';
      case AiProviderPreset.openai:
        return 'OpenAI';
      case AiProviderPreset.qwen:
        return '通义千问';
      case AiProviderPreset.kimi:
        return 'Kimi';
      case AiProviderPreset.siliconflow:
        return '硅基流动';
      case AiProviderPreset.openrouter:
        return 'OpenRouter';
      case AiProviderPreset.custom:
        return '自定义';
    }
  }

  String get defaultBaseUrl {
    switch (this) {
      case AiProviderPreset.deepseek:
        return 'https://api.deepseek.com/v1';
      case AiProviderPreset.openai:
        return 'https://api.openai.com/v1';
      case AiProviderPreset.qwen:
        return 'https://dashscope.aliyuncs.com/compatible-mode/v1';
      case AiProviderPreset.kimi:
        return 'https://api.moonshot.cn/v1';
      case AiProviderPreset.siliconflow:
        return 'https://api.siliconflow.cn/v1';
      case AiProviderPreset.openrouter:
        return 'https://openrouter.ai/api/v1';
      case AiProviderPreset.custom:
        return '';
    }
  }

  String get defaultModel {
    switch (this) {
      case AiProviderPreset.deepseek:
        return 'deepseek-chat';
      case AiProviderPreset.openai:
        return 'gpt-4o-mini';
      case AiProviderPreset.qwen:
        return 'qwen-plus';
      case AiProviderPreset.kimi:
        return 'moonshot-v1-auto';
      case AiProviderPreset.siliconflow:
        return 'deepseek-ai/DeepSeek-V3';
      case AiProviderPreset.openrouter:
        return 'openai/gpt-4o-mini';
      case AiProviderPreset.custom:
        return '';
    }
  }

  NativeWebSearchMode get suggestedNativeSearch {
    switch (this) {
      case AiProviderPreset.qwen:
        return NativeWebSearchMode.qwen;
      case AiProviderPreset.kimi:
        return NativeWebSearchMode.kimi;
      case AiProviderPreset.openrouter:
        return NativeWebSearchMode.openrouter;
      case AiProviderPreset.deepseek:
      case AiProviderPreset.openai:
      case AiProviderPreset.siliconflow:
      case AiProviderPreset.custom:
        return NativeWebSearchMode.off;
    }
  }
}

enum NativeWebSearchMode { off, qwen, kimi, openrouter, zhipu, customJson }

extension NativeWebSearchModeInfo on NativeWebSearchMode {
  String get label {
    switch (this) {
      case NativeWebSearchMode.off:
        return '关闭';
      case NativeWebSearchMode.qwen:
        return '通义千问 (enable_search)';
      case NativeWebSearchMode.kimi:
        return r'Kimi ($web_search)';
      case NativeWebSearchMode.openrouter:
        return 'OpenRouter (:online)';
      case NativeWebSearchMode.zhipu:
        return '智谱 (web_search)';
      case NativeWebSearchMode.customJson:
        return '自定义 JSON 参数';
    }
  }
}

enum ExternalSearchProvider { none, tavily, brave, serper }

extension ExternalSearchProviderInfo on ExternalSearchProvider {
  String get label {
    switch (this) {
      case ExternalSearchProvider.none:
        return '未启用';
      case ExternalSearchProvider.tavily:
        return 'Tavily';
      case ExternalSearchProvider.brave:
        return 'Brave';
      case ExternalSearchProvider.serper:
        return 'Serper';
    }
  }
}

/// BYOK 配置：非密钥设置保存在本机，密钥仅在当前会话内存中。
@immutable
class AiConfig {
  const AiConfig({
    this.enabled = false,
    this.providerPreset = AiProviderPreset.deepseek,
    this.baseUrl = 'https://api.deepseek.com/v1',
    this.model = 'deepseek-chat',
    this.apiKey = '',
    this.nativeWebSearchMode = NativeWebSearchMode.off,
    this.customNativeSearchJson = '',
    this.externalSearchProvider = ExternalSearchProvider.none,
    this.externalSearchApiKey = '',
    this.includeSelectedText = true,
    this.includeCurrentParagraph = true,
    this.includeReferenceParagraph = true,
  });

  final bool enabled;
  final AiProviderPreset providerPreset;
  final String baseUrl;
  final String model;
  final String apiKey;
  final NativeWebSearchMode nativeWebSearchMode;
  final String customNativeSearchJson;
  final ExternalSearchProvider externalSearchProvider;
  final String externalSearchApiKey;
  final bool includeSelectedText;
  final bool includeCurrentParagraph;
  final bool includeReferenceParagraph;

  bool get isModelConfigured =>
      isSafeEndpoint && model.trim().isNotEmpty && apiKey.trim().isNotEmpty;

  /// 仅当选择了搜索提供商且填写了非空 Search API Key 时才启用独立外接搜索。
  bool get isExternalSearchEnabled =>
      externalSearchProvider != ExternalSearchProvider.none &&
      externalSearchApiKey.trim().isNotEmpty;

  bool get isNativeSearchEnabled =>
      nativeWebSearchMode != NativeWebSearchMode.off;

  bool get isAnyWebSearchConfigured =>
      isNativeSearchEnabled || isExternalSearchEnabled;

  bool get isSafeEndpoint {
    final uri = Uri.tryParse(baseUrl.trim());
    return uri != null &&
        uri.scheme == 'https' &&
        uri.host.isNotEmpty &&
        uri.userInfo.isEmpty &&
        !uri.hasQuery &&
        !uri.hasFragment;
  }

  String get normalizedChatEndpoint {
    if (!isSafeEndpoint) {
      throw const FormatException('API Base URL 必须是有效的 HTTPS 地址');
    }
    final trimmed = baseUrl.trim().replaceAll(RegExp(r'/+$'), '');
    if (trimmed.endsWith('/chat/completions')) {
      return trimmed;
    }
    return '$trimmed/chat/completions';
  }

  /// 按当前「模型原生联网」配置为 `/chat/completions` 请求体注入厂商原生联网参数。
  Map<String, dynamic> applyNativeWebSearch(
    Map<String, dynamic> basePayload, {
    required bool enableWebSearch,
  }) {
    final payload = Map<String, dynamic>.from(basePayload);
    if (!enableWebSearch || nativeWebSearchMode == NativeWebSearchMode.off) {
      return payload;
    }

    switch (nativeWebSearchMode) {
      case NativeWebSearchMode.off:
        return payload;
      case NativeWebSearchMode.qwen:
        payload['enable_search'] = true;
        return payload;
      case NativeWebSearchMode.kimi:
        final tools = _cloneTools(payload['tools']);
        final hasBuiltin = tools.any(
          (t) =>
              t['type'] == 'builtin_function' &&
              (t['function'] is Map) &&
              (t['function'] as Map)['name'] == r'$web_search',
        );
        if (!hasBuiltin) {
          tools.add(<String, dynamic>{
            'type': 'builtin_function',
            'function': <String, dynamic>{'name': r'$web_search'},
          });
        }
        payload['tools'] = tools;
        return payload;
      case NativeWebSearchMode.openrouter:
        final currentModel = (payload['model'] ?? model).toString().trim();
        if (currentModel.isNotEmpty && !currentModel.endsWith(':online')) {
          payload['model'] = '$currentModel:online';
        }
        return payload;
      case NativeWebSearchMode.zhipu:
        final tools = _cloneTools(payload['tools']);
        final hasZhipuSearch = tools.any((t) => t['type'] == 'web_search');
        if (!hasZhipuSearch) {
          tools.add(<String, dynamic>{
            'type': 'web_search',
            'web_search': <String, dynamic>{
              'enable': true,
              'search_result': true,
            },
          });
        }
        payload['tools'] = tools;
        return payload;
      case NativeWebSearchMode.customJson:
        final raw = customNativeSearchJson.trim();
        if (raw.isEmpty) return payload;
        try {
          final decoded = jsonDecode(raw);
          if (decoded is Map) {
            for (final entry in decoded.entries) {
              payload[entry.key.toString()] = entry.value;
            }
          }
        } catch (_) {
          // Ignore malformed custom JSON safely rather than crashing requests.
        }
        return payload;
    }
  }

  List<Map<String, dynamic>> _cloneTools(dynamic rawTools) {
    if (rawTools is! List) return <Map<String, dynamic>>[];
    return rawTools
        .whereType<Map>()
        .map((m) => m.map((k, v) => MapEntry(k.toString(), v)))
        .toList();
  }

  AiConfig copyWith({
    bool? enabled,
    AiProviderPreset? providerPreset,
    String? baseUrl,
    String? model,
    String? apiKey,
    NativeWebSearchMode? nativeWebSearchMode,
    String? customNativeSearchJson,
    ExternalSearchProvider? externalSearchProvider,
    String? externalSearchApiKey,
    bool? includeSelectedText,
    bool? includeCurrentParagraph,
    bool? includeReferenceParagraph,
  }) {
    return AiConfig(
      enabled: enabled ?? this.enabled,
      providerPreset: providerPreset ?? this.providerPreset,
      baseUrl: baseUrl ?? this.baseUrl,
      model: model ?? this.model,
      apiKey: apiKey ?? this.apiKey,
      nativeWebSearchMode: nativeWebSearchMode ?? this.nativeWebSearchMode,
      customNativeSearchJson:
          customNativeSearchJson ?? this.customNativeSearchJson,
      externalSearchProvider:
          externalSearchProvider ?? this.externalSearchProvider,
      externalSearchApiKey: externalSearchApiKey ?? this.externalSearchApiKey,
      includeSelectedText: includeSelectedText ?? this.includeSelectedText,
      includeCurrentParagraph:
          includeCurrentParagraph ?? this.includeCurrentParagraph,
      includeReferenceParagraph:
          includeReferenceParagraph ?? this.includeReferenceParagraph,
    );
  }

  Map<String, dynamic> toJson() => <String, dynamic>{
    'enabled': enabled,
    'providerPreset': providerPreset.name,
    'baseUrl': baseUrl,
    'model': model,
    'nativeWebSearchMode': nativeWebSearchMode.name,
    'customNativeSearchJson': customNativeSearchJson,
    'externalSearchProvider': externalSearchProvider.name,
    'includeSelectedText': includeSelectedText,
    'includeCurrentParagraph': includeCurrentParagraph,
    'includeReferenceParagraph': includeReferenceParagraph,
  };

  factory AiConfig.fromJson(Map<String, dynamic> json) {
    final presetName = (json['providerPreset'] ?? 'deepseek').toString();
    final preset = AiProviderPreset.values.firstWhere(
      (p) => p.name == presetName,
      orElse: () => AiProviderPreset.deepseek,
    );

    final nativeName = (json['nativeWebSearchMode'] ?? 'off').toString();
    final nativeMode = NativeWebSearchMode.values.firstWhere(
      (m) => m.name == nativeName,
      orElse: () => NativeWebSearchMode.off,
    );

    final extName = (json['externalSearchProvider'] ?? 'none').toString();
    final extProvider = ExternalSearchProvider.values.firstWhere(
      (p) => p.name == extName,
      orElse: () => ExternalSearchProvider.none,
    );

    return AiConfig(
      enabled: json['enabled'] == true,
      providerPreset: preset,
      baseUrl: (json['baseUrl'] ?? preset.defaultBaseUrl).toString().trim(),
      model: (json['model'] ?? preset.defaultModel).toString().trim(),
      nativeWebSearchMode: nativeMode,
      customNativeSearchJson: (json['customNativeSearchJson'] ?? '').toString(),
      externalSearchProvider: extProvider,
      includeSelectedText: json['includeSelectedText'] != false,
      includeCurrentParagraph: json['includeCurrentParagraph'] != false,
      includeReferenceParagraph: json['includeReferenceParagraph'] != false,
    );
  }
}

/// 使用 SharedPreferences 将 BYOK 配置仅保存在本机。
class AiConfigStorage {
  const AiConfigStorage();

  static const String _storageKey = 'openbook_mobile_byok_ai_config_v1';

  Future<AiConfig> load() async {
    try {
      final prefs = await SharedPreferences.getInstance();
      final raw = prefs.getString(_storageKey);
      if (raw == null || raw.trim().isEmpty) {
        return const AiConfig();
      }
      final decoded = jsonDecode(raw);
      if (decoded is Map) {
        final config = AiConfig.fromJson(
          decoded.map((k, v) => MapEntry(k.toString(), v)),
        );
        // Remove keys from legacy plaintext preferences on first startup.
        if (decoded.containsKey('apiKey') ||
            decoded.containsKey('externalSearchApiKey')) {
          await prefs.setString(_storageKey, jsonEncode(config.toJson()));
        }
        return config;
      }
    } catch (_) {
      // Safe fallback to defaults if preferences unavailable.
    }
    return const AiConfig();
  }

  Future<void> save(AiConfig config) async {
    try {
      final prefs = await SharedPreferences.getInstance();
      await prefs.setString(_storageKey, jsonEncode(config.toJson()));
    } catch (_) {
      // Ignore storage errors gracefully in constrained test environments.
    }
  }
}

@immutable
class UserDocumentAttachment {
  const UserDocumentAttachment({
    required this.id,
    required this.fileName,
    required this.extension,
    required this.sizeBytes,
    required this.extractedText,
  });

  final String id;
  final String fileName;
  final String extension;
  final int sizeBytes;
  final String extractedText;

  int get charCount => extractedText.length;
}

@immutable
class BookCitation {
  const BookCitation({
    required this.bookId,
    required this.bookTitle,
    required this.chapterId,
    this.blockId,
    required this.rawLabel,
  });

  final String bookId;
  final String bookTitle;
  final String chapterId;
  final String? blockId;
  final String rawLabel;

  String get displayLabel {
    final loc = blockId != null && blockId!.isNotEmpty ? blockId! : chapterId;
    return '$bookTitle · $loc';
  }
}

@immutable
class CitationJumpTarget {
  const CitationJumpTarget({
    required this.bookId,
    required this.chapterId,
    this.blockId,
  });

  final String bookId;
  final String chapterId;
  final String? blockId;
}

@immutable
class ExportedDocumentFile {
  const ExportedDocumentFile({
    required this.filePath,
    required this.fileName,
    required this.format,
    required this.title,
    required this.sizeBytes,
  });

  final String filePath;
  final String fileName;
  final String format;
  final String title;
  final int sizeBytes;
}

@immutable
class ToolTraceItem {
  const ToolTraceItem({
    required this.toolName,
    required this.summary,
    this.succeeded = true,
  });

  final String toolName;
  final String summary;
  final bool succeeded;
}

@immutable
class AiChatMessage {
  const AiChatMessage({
    required this.id,
    required this.isUser,
    required this.content,
    this.attachments = const <UserDocumentAttachment>[],
    this.toolTraces = const <ToolTraceItem>[],
    this.citations = const <BookCitation>[],
    this.exportedFiles = const <ExportedDocumentFile>[],
    required this.createdAt,
  });

  final String id;
  final bool isUser;
  final String content;
  final List<UserDocumentAttachment> attachments;
  final List<ToolTraceItem> toolTraces;
  final List<BookCitation> citations;
  final List<ExportedDocumentFile> exportedFiles;
  final DateTime createdAt;
}

enum DeepResearchTemplate {
  conceptTrace,
  bookOverview,
  crossBookCompare,
  translationCritique,
}

extension DeepResearchTemplateInfo on DeepResearchTemplate {
  String get label {
    switch (this) {
      case DeepResearchTemplate.conceptTrace:
        return '概念溯源';
      case DeepResearchTemplate.bookOverview:
        return '全书脉络';
      case DeepResearchTemplate.crossBookCompare:
        return '跨书对比';
      case DeepResearchTemplate.translationCritique:
        return '译文与术语评析';
    }
  }

  String get promptHint {
    switch (this) {
      case DeepResearchTemplate.conceptTrace:
        return '系统梳理核心概念的定义、历史演变、关键争论与各章节出处';
      case DeepResearchTemplate.bookOverview:
        return '提炼全书问题意识、论证结构、关键章节转折与核心结论';
      case DeepResearchTemplate.crossBookCompare:
        return '对比多部著作与参考资料在同一议题上的立场异同、方法分歧与互补关系';
      case DeepResearchTemplate.translationCritique:
        return '对照原文与中文译文，分析关键术语译法、语境差异与表达得失';
    }
  }
}

enum DeepResearchStage { decompose, retrieveAndRead, gapFill, synthesize }

extension DeepResearchStageInfo on DeepResearchStage {
  String get label {
    switch (this) {
      case DeepResearchStage.decompose:
        return '1. 拆解子问题';
      case DeepResearchStage.retrieveAndRead:
        return '2. 多轮跨章检索精读';
      case DeepResearchStage.gapFill:
        return '3. 缺口补充检索';
      case DeepResearchStage.synthesize:
        return '4. 生成结构化研究报告';
    }
  }
}

@immutable
class DeepResearchProgress {
  const DeepResearchProgress({
    required this.currentStage,
    required this.completedStages,
    required this.statusMessage,
    this.subQuestions = const <String>[],
    this.evidenceCount = 0,
  });

  final DeepResearchStage currentStage;
  final Set<DeepResearchStage> completedStages;
  final String statusMessage;
  final List<String> subQuestions;
  final int evidenceCount;
}

@immutable
class DeepResearchReport {
  const DeepResearchReport({
    required this.topic,
    required this.template,
    required this.sourceTitles,
    required this.subQuestions,
    required this.markdown,
    required this.citations,
    required this.evidenceCount,
    required this.createdAt,
  });

  final String topic;
  final DeepResearchTemplate template;
  final List<String> sourceTitles;
  final List<String> subQuestions;
  final String markdown;
  final List<BookCitation> citations;
  final int evidenceCount;
  final DateTime createdAt;
}

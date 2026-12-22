import 'package:flutter/material.dart';
import 'package:http/http.dart' as http;

import '../models/ai_config.dart';
import '../models/book_models.dart';
import '../services/ai_companion_service.dart';
import '../services/deep_research_service.dart';
import '../services/document_service.dart';
import '../state/app_controller.dart';
import '../theme/app_theme.dart';

class AiCompanionScreen extends StatefulWidget {
  const AiCompanionScreen({
    super.key,
    required this.controller,
    this.currentBook,
    this.currentChapterId,
    this.initialSelectedBlock,
    this.initialTabIndex = 0,
    this.aiService = const AiCompanionService(),
    this.deepResearchService = const DeepResearchService(),
    this.documentService = const DocumentService(),
    this.httpClient,
    this.initialMessages,
    this.initialAttachments,
    this.initialReport,
    this.initialResearchProgress,
  });

  final AppController controller;
  final BookSummary? currentBook;
  final String? currentChapterId;
  final TextBlock? initialSelectedBlock;
  final int initialTabIndex;
  final AiCompanionService aiService;
  final DeepResearchService deepResearchService;
  final DocumentService documentService;
  final http.Client? httpClient;
  final List<AiChatMessage>? initialMessages;
  final List<UserDocumentAttachment>? initialAttachments;
  final DeepResearchReport? initialReport;
  final DeepResearchProgress? initialResearchProgress;

  @override
  State<AiCompanionScreen> createState() => _AiCompanionScreenState();
}

class _AiCompanionScreenState extends State<AiCompanionScreen> {
  late int _tabIndex;

  // Chat state
  late final TextEditingController _chatInputController;
  final ScrollController _chatScrollController = ScrollController();
  late final List<AiChatMessage> _messages;
  late final List<UserDocumentAttachment> _attachments;
  TextBlock? _selectedBlock;
  bool _chatSending = false;
  bool _allowChatWebSearch = false;
  String? _chatError;

  // Deep Research state
  late final TextEditingController _researchTopicController;
  final Set<String> _selectedBookIds = <String>{};
  DeepResearchTemplate _researchTemplate = DeepResearchTemplate.conceptTrace;
  bool _allowResearchWebSearch = false;
  bool _researchRunning = false;
  DeepResearchProgress? _researchProgress;
  DeepResearchReport? _researchReport;
  String? _researchError;
  ExportedDocumentFile? _lastExportedReportFile;

  // BYOK Settings form controllers
  late AiProviderPreset _preset;
  late final TextEditingController _baseUrlController;
  late final TextEditingController _modelController;
  late final TextEditingController _apiKeyController;
  late NativeWebSearchMode _nativeSearchMode;
  late final TextEditingController _customSearchJsonController;
  late ExternalSearchProvider _externalSearchProvider;
  late final TextEditingController _externalSearchKeyController;
  bool _obscureModelKey = true;
  bool _obscureSearchKey = true;
  bool _testingConnection = false;
  String? _connectionResult;

  @override
  void initState() {
    super.initState();
    _tabIndex = widget.initialTabIndex.clamp(0, 2);
    _selectedBlock = widget.initialSelectedBlock;
    _messages = List<AiChatMessage>.from(
      widget.initialMessages ?? const <AiChatMessage>[],
    );
    _attachments = List<UserDocumentAttachment>.from(
      widget.initialAttachments ?? const <UserDocumentAttachment>[],
    );
    _researchReport = widget.initialReport;
    _researchProgress = widget.initialResearchProgress;

    _chatInputController = TextEditingController(
      text: widget.initialSelectedBlock != null
          ? '请结合上下文与原文解读这段内容，并指出关键术语译法。'
          : '',
    );
    _researchTopicController = TextEditingController(
      text: widget.initialReport?.topic ?? '',
    );

    if (widget.currentBook != null) {
      _selectedBookIds.add(widget.currentBook!.id);
    } else if (widget.controller.books.isNotEmpty) {
      _selectedBookIds.add(widget.controller.books.first.id);
    }

    final cfg = widget.controller.aiConfig;
    _preset = cfg.providerPreset;
    _baseUrlController = TextEditingController(text: cfg.baseUrl);
    _modelController = TextEditingController(text: cfg.model);
    _apiKeyController = TextEditingController(text: cfg.apiKey);
    _nativeSearchMode = cfg.nativeWebSearchMode;
    _customSearchJsonController = TextEditingController(
      text: cfg.customNativeSearchJson,
    );
    _externalSearchProvider = cfg.externalSearchProvider;
    _externalSearchKeyController = TextEditingController(
      text: cfg.externalSearchApiKey,
    );
    _allowChatWebSearch = cfg.isAnyWebSearchConfigured;
    _allowResearchWebSearch = cfg.isAnyWebSearchConfigured;
  }

  @override
  void dispose() {
    _chatInputController.dispose();
    _chatScrollController.dispose();
    _researchTopicController.dispose();
    _baseUrlController.dispose();
    _modelController.dispose();
    _apiKeyController.dispose();
    _customSearchJsonController.dispose();
    _externalSearchKeyController.dispose();
    super.dispose();
  }

  AiConfig _buildConfigFromForm() {
    return AiConfig(
      enabled: widget.controller.aiConfig.enabled,
      providerPreset: _preset,
      baseUrl: _baseUrlController.text.trim(),
      model: _modelController.text.trim(),
      apiKey: _apiKeyController.text.trim(),
      nativeWebSearchMode: _nativeSearchMode,
      customNativeSearchJson: _customSearchJsonController.text.trim(),
      externalSearchProvider: _externalSearchProvider,
      externalSearchApiKey: _externalSearchKeyController.text.trim(),
    );
  }

  Future<void> _saveAiConfig() async {
    final next = _buildConfigFromForm();
    if (!next.isSafeEndpoint) {
      _showSnack('API Base URL 必须是有效的 HTTPS 地址');
      return;
    }
    await widget.controller.updateAiConfig(next);
    setState(() {
      if (!next.isAnyWebSearchConfigured) {
        _allowChatWebSearch = false;
        _allowResearchWebSearch = false;
      }
    });
    _showSnack('已保存配置；API Key 仅保留于本次会话');
  }

  Future<void> _testAiConnection() async {
    final cfg = _buildConfigFromForm();
    setState(() {
      _testingConnection = true;
      _connectionResult = null;
    });
    try {
      final msg = await widget.aiService.testConnection(
        cfg,
        client: widget.httpClient,
      );
      if (!mounted) return;
      setState(() => _connectionResult = msg);
    } catch (e) {
      if (!mounted) return;
      setState(() => _connectionResult = e.toString());
    } finally {
      if (mounted) {
        setState(() => _testingConnection = false);
      }
    }
  }

  Future<void> _pickDocuments() async {
    try {
      final picked = await widget.documentService.pickAndExtractDocuments();
      if (picked.isEmpty || !mounted) return;
      setState(() {
        _attachments.addAll(picked);
      });
      _showSnack('已读取 ${picked.length} 份参考文档');
    } catch (e) {
      if (!mounted) return;
      _showSnack('读取文档失败：$e');
    }
  }

  Future<void> _sendChatMessage([String? presetPrompt]) async {
    final text = (presetPrompt ?? _chatInputController.text).trim();
    if (text.isEmpty || _chatSending) return;

    final config = widget.controller.aiConfig;
    if (!config.isModelConfigured) {
      setState(() {
        _chatError = '尚未配置模型 API Key，请先在「API 设置」填写后保存';
        _tabIndex = 2;
      });
      return;
    }

    final userMsg = AiChatMessage(
      id: 'user_${DateTime.now().microsecondsSinceEpoch}',
      isUser: true,
      content: text,
      attachments: List<UserDocumentAttachment>.from(_attachments),
      createdAt: DateTime.now(),
    );

    setState(() {
      _chatError = null;
      _chatSending = true;
      _messages.add(userMsg);
      _chatInputController.clear();
    });
    _scrollChatToEnd();

    try {
      final reply = await widget.aiService.sendMessage(
        config: config,
        history: _messages.sublist(0, _messages.length - 1),
        userText: text,
        books: widget.controller.books,
        currentBook: widget.currentBook,
        currentChapterId: widget.currentChapterId,
        selectedBlock: _selectedBlock,
        attachments: _attachments,
        allowWebSearch: _allowChatWebSearch && config.isAnyWebSearchConfigured,
        semanticServerUrl: widget.controller.settings.semanticServerUrl,
        client: widget.httpClient,
      );
      if (!mounted) return;
      setState(() {
        _messages.add(reply);
      });
      _scrollChatToEnd();
    } catch (e) {
      if (!mounted) return;
      setState(() => _chatError = e.toString());
    } finally {
      if (mounted) {
        setState(() => _chatSending = false);
      }
    }
  }

  void _scrollChatToEnd() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (_chatScrollController.hasClients) {
        _chatScrollController.jumpTo(
          _chatScrollController.position.maxScrollExtent,
        );
      }
    });
  }

  Future<void> _startDeepResearch() async {
    if (_researchRunning) return;
    final config = widget.controller.aiConfig;
    if (!config.isModelConfigured) {
      setState(() {
        _researchError = '请先在「API 设置」填写模型 API Key 后再启动深度研究';
        _tabIndex = 2;
      });
      return;
    }

    final selectedBooks = widget.controller.books
        .where((b) => _selectedBookIds.contains(b.id))
        .toList();
    if (selectedBooks.isEmpty && _attachments.isEmpty) {
      setState(() => _researchError = '请至少勾选一本书或附加一份参考文档');
      return;
    }

    setState(() {
      _researchRunning = true;
      _researchError = null;
      _lastExportedReportFile = null;
    });

    try {
      final report = await widget.deepResearchService.runResearch(
        config: config,
        topic: _researchTopicController.text.trim().isEmpty
            ? _researchTemplate.label
            : _researchTopicController.text.trim(),
        template: _researchTemplate,
        selectedBooks: selectedBooks,
        attachments: _attachments,
        allowWebSearch:
            _allowResearchWebSearch && config.isAnyWebSearchConfigured,
        semanticServerUrl: widget.controller.settings.semanticServerUrl,
        client: widget.httpClient,
        onProgress: (progress) {
          if (!mounted) return;
          setState(() => _researchProgress = progress);
        },
      );
      if (!mounted) return;
      setState(() => _researchReport = report);
    } catch (e) {
      if (!mounted) return;
      setState(() => _researchError = e.toString());
    } finally {
      if (mounted) {
        setState(() => _researchRunning = false);
      }
    }
  }

  Future<void> _exportReport(String format) async {
    final report = _researchReport;
    if (report == null) return;
    try {
      final file = await widget.documentService.createExportedFile(
        filename: '${report.topic}_深度研究报告',
        format: format,
        title: '${report.topic} · 深度研究报告',
        markdownContent: report.markdown,
      );
      if (!mounted) return;
      setState(() => _lastExportedReportFile = file);
      _showSnack('已生成 ${file.fileName}（${_formatBytes(file.sizeBytes)}）');
      await widget.documentService.shareExportedFile(file);
    } catch (e) {
      if (!mounted) return;
      _showSnack('导出失败：$e');
    }
  }

  void _jumpToCitation(BookCitation citation) {
    Navigator.of(context).pop(
      CitationJumpTarget(
        bookId: citation.bookId,
        chapterId: citation.chapterId,
        blockId: citation.blockId,
      ),
    );
  }

  void _showSnack(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(content: Text(message)));
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: widget.controller,
      builder: (context, _) {
        final eink = widget.controller.settings.einkMode;
        final palette = OpenBookPalette.resolve(context, einkMode: eink);
        final highContrast = palette.einkMode;

        return Scaffold(
          appBar: AppBar(
            titleSpacing: Navigator.of(context).canPop() ? 0 : 16,
            title: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Text(
                  'AI 伴读与深度研究',
                  style: TextStyle(
                    fontSize: 16,
                    fontWeight: FontWeight.w700,
                    color: palette.ink,
                  ),
                ),
                Text(
                  widget.currentBook != null
                      ? '当前书籍：《${widget.currentBook!.title}》 · BYOK 本地直连'
                      : '本地书架 ${widget.controller.books.length} 本 · BYOK 本地直连',
                  style: TextStyle(fontSize: 11, color: palette.inkSecondary),
                ),
              ],
            ),
            bottom: PreferredSize(
              preferredSize: const Size.fromHeight(44),
              child: Column(
                children: <Widget>[
                  Container(height: 1, color: palette.border),
                  Padding(
                    padding: const EdgeInsets.fromLTRB(12, 6, 12, 6),
                    child: Row(
                      children: <Widget>[
                        _buildTopTab(
                          0,
                          '伴读对话',
                          const Key('ai_tab_chat'),
                          palette,
                          highContrast,
                        ),
                        const SizedBox(width: 6),
                        _buildTopTab(
                          1,
                          '深度研究',
                          const Key('ai_tab_research'),
                          palette,
                          highContrast,
                        ),
                        const SizedBox(width: 6),
                        _buildTopTab(
                          2,
                          'API 设置',
                          const Key('ai_tab_settings'),
                          palette,
                          highContrast,
                        ),
                      ],
                    ),
                  ),
                  Container(height: 1, color: palette.border),
                ],
              ),
            ),
          ),
          body: IndexedStack(
            index: _tabIndex,
            children: <Widget>[
              _buildChatTab(palette, highContrast),
              _buildDeepResearchTab(palette, highContrast),
              _buildSettingsTab(palette, highContrast),
            ],
          ),
        );
      },
    );
  }

  Widget _buildTopTab(
    int index,
    String label,
    Key key,
    OpenBookPalette palette,
    bool highContrast,
  ) {
    final selected = _tabIndex == index;
    return Expanded(
      child: GestureDetector(
        key: key,
        onTap: () => setState(() => _tabIndex = index),
        child: Container(
          height: 31,
          alignment: Alignment.center,
          decoration: BoxDecoration(
            color: selected ? palette.accent : palette.surface,
            borderRadius: highContrast
                ? BorderRadius.zero
                : BorderRadius.circular(8),
            border: Border.all(
              color: selected ? palette.accent : palette.border,
              width: 1,
            ),
          ),
          child: Text(
            label,
            style: TextStyle(
              fontSize: 12.5,
              fontWeight: FontWeight.w700,
              color: selected ? palette.accentForeground : palette.ink,
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildChatTab(OpenBookPalette palette, bool highContrast) {
    final cfg = widget.controller.aiConfig;

    return Column(
      children: <Widget>[
        Container(
          width: double.infinity,
          padding: const EdgeInsets.fromLTRB(12, 8, 12, 8),
          decoration: BoxDecoration(
            color: palette.background,
            border: Border(bottom: BorderSide(color: palette.border)),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Wrap(
                spacing: 6,
                runSpacing: 6,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: <Widget>[
                  GestureDetector(
                    key: const Key('ai_attach_button'),
                    onTap: _pickDocuments,
                    child: Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 8,
                        vertical: 4,
                      ),
                      decoration: BoxDecoration(
                        color: palette.surface,
                        border: Border.all(color: palette.border),
                        borderRadius: highContrast
                            ? BorderRadius.zero
                            : BorderRadius.circular(6),
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          Icon(Icons.attach_file, size: 14, color: palette.ink),
                          const SizedBox(width: 3),
                          Text(
                            '附加 .docx/.pdf',
                            style: TextStyle(
                              fontSize: 11.5,
                              fontWeight: FontWeight.w600,
                              color: palette.ink,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                  GestureDetector(
                    key: const Key('ai_web_search_toggle'),
                    onTap: () {
                      if (!cfg.isAnyWebSearchConfigured) {
                        _showSnack('请先在「API 设置」开启模型原生联网或填写搜索 Key');
                        return;
                      }
                      setState(
                        () => _allowChatWebSearch = !_allowChatWebSearch,
                      );
                    },
                    child: Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 8,
                        vertical: 4,
                      ),
                      decoration: BoxDecoration(
                        color:
                            (_allowChatWebSearch &&
                                cfg.isAnyWebSearchConfigured)
                            ? palette.accent
                            : palette.surface,
                        border: Border.all(
                          color:
                              (_allowChatWebSearch &&
                                  cfg.isAnyWebSearchConfigured)
                              ? palette.accent
                              : palette.border,
                        ),
                        borderRadius: highContrast
                            ? BorderRadius.zero
                            : BorderRadius.circular(6),
                      ),
                      child: Text(
                        (_allowChatWebSearch && cfg.isAnyWebSearchConfigured)
                            ? '联网：开'
                            : '联网：关',
                        style: TextStyle(
                          fontSize: 11.5,
                          fontWeight: FontWeight.w600,
                          color:
                              (_allowChatWebSearch &&
                                  cfg.isAnyWebSearchConfigured)
                              ? palette.accentForeground
                              : palette.inkSecondary,
                        ),
                      ),
                    ),
                  ),
                  ..._attachments.map(
                    (att) => Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 7,
                        vertical: 3,
                      ),
                      decoration: BoxDecoration(
                        color: highContrast
                            ? Colors.white
                            : palette.surfaceMuted,
                        border: Border.all(color: palette.border),
                        borderRadius: highContrast
                            ? BorderRadius.zero
                            : BorderRadius.circular(6),
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          Icon(
                            Icons.description_outlined,
                            size: 13,
                            color: palette.ink,
                          ),
                          const SizedBox(width: 4),
                          Text(
                            att.fileName,
                            style: TextStyle(
                              fontSize: 11,
                              fontWeight: FontWeight.w600,
                              color: palette.ink,
                            ),
                          ),
                          const SizedBox(width: 4),
                          GestureDetector(
                            onTap: () => setState(
                              () => _attachments.removeWhere(
                                (a) => a.id == att.id,
                              ),
                            ),
                            child: Icon(
                              Icons.close,
                              size: 13,
                              color: palette.ink,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ],
              ),
              if (_selectedBlock != null) ...<Widget>[
                const SizedBox(height: 6),
                Container(
                  width: double.infinity,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 8,
                    vertical: 5,
                  ),
                  decoration: BoxDecoration(
                    color: palette.surface,
                    border: Border(
                      left: BorderSide(color: palette.accent, width: 2.5),
                      top: BorderSide(color: palette.border),
                      right: BorderSide(color: palette.border),
                      bottom: BorderSide(color: palette.border),
                    ),
                  ),
                  child: Row(
                    children: <Widget>[
                      Expanded(
                        child: Text(
                          '已选段落 ${_selectedBlock!.id}：${_selectedBlock!.displayTranslation}',
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontSize: 11.5,
                            color: palette.inkSecondary,
                          ),
                        ),
                      ),
                      GestureDetector(
                        onTap: () => setState(() => _selectedBlock = null),
                        child: Icon(Icons.close, size: 15, color: palette.ink),
                      ),
                    ],
                  ),
                ),
              ],
            ],
          ),
        ),
        Expanded(
          child: _messages.isEmpty
              ? _buildEmptyChatState(palette, highContrast)
              : ListView.separated(
                  controller: _chatScrollController,
                  padding: const EdgeInsets.fromLTRB(12, 12, 12, 16),
                  itemCount: _messages.length,
                  separatorBuilder: (_, _) => const SizedBox(height: 10),
                  itemBuilder: (context, index) =>
                      _buildChatBubble(_messages[index], palette, highContrast),
                ),
        ),
        if (_chatError != null)
          Container(
            width: double.infinity,
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
            color: highContrast ? Colors.black : const Color(0xFFFDECEA),
            child: Text(
              _chatError!,
              style: TextStyle(
                fontSize: 12,
                color: highContrast ? Colors.white : const Color(0xFFB3261E),
              ),
            ),
          ),
        Container(
          padding: const EdgeInsets.fromLTRB(12, 8, 12, 10),
          decoration: BoxDecoration(
            color: palette.surface,
            border: Border(top: BorderSide(color: palette.border)),
          ),
          child: SafeArea(
            top: false,
            child: Row(
              children: <Widget>[
                Expanded(
                  child: TextField(
                    key: const Key('ai_chat_input'),
                    controller: _chatInputController,
                    minLines: 1,
                    maxLines: 3,
                    textInputAction: TextInputAction.send,
                    onSubmitted: (_) => _sendChatMessage(),
                    style: TextStyle(fontSize: 13.5, color: palette.ink),
                    decoration: const InputDecoration(
                      isDense: true,
                      hintText: '结合本书原文、书架或附件提问…',
                    ),
                  ),
                ),
                const SizedBox(width: 8),
                FilledButton(
                  key: const Key('ai_send_button'),
                  onPressed: _chatSending ? null : () => _sendChatMessage(),
                  style: FilledButton.styleFrom(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 14,
                      vertical: 11,
                    ),
                  ),
                  child: Text(
                    _chatSending ? '思考中' : '发送',
                    style: const TextStyle(fontSize: 13),
                  ),
                ),
              ],
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildEmptyChatState(OpenBookPalette palette, bool highContrast) {
    final prompts = <String>[
      '梳理当前章节核心线索，并附段号引用',
      '对照原文与中文译文，赏析关键句子译法',
      '帮我整理本章读书笔记并生成 .docx 文件',
    ];
    return ListView(
      padding: const EdgeInsets.all(16),
      children: <Widget>[
        Text(
          '基于本地双语书库的伴读助手',
          style: TextStyle(
            fontSize: 15,
            fontWeight: FontWeight.w700,
            color: palette.ink,
          ),
        ),
        const SizedBox(height: 6),
        Text(
          '直连你自带的 OpenAI 兼容模型 API，自动调用本地书库检索、双语精读与文件导出工具，回复中的引用芯片可直接跳转至对应书页段落。',
          style: TextStyle(
            fontSize: 12.5,
            height: 1.5,
            color: palette.inkSecondary,
          ),
        ),
        const SizedBox(height: 14),
        ...prompts.map(
          (p) => Padding(
            padding: const EdgeInsets.only(bottom: 8),
            child: InkWell(
              onTap: () => _sendChatMessage(p),
              child: Container(
                width: double.infinity,
                padding: const EdgeInsets.all(11),
                decoration: BoxDecoration(
                  color: palette.surface,
                  border: Border.all(color: palette.border),
                  borderRadius: highContrast
                      ? BorderRadius.zero
                      : BorderRadius.circular(10),
                ),
                child: Row(
                  children: <Widget>[
                    Icon(
                      Icons.auto_awesome_outlined,
                      size: 15,
                      color: palette.accent,
                    ),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Text(
                        p,
                        style: TextStyle(fontSize: 13, color: palette.ink),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildChatBubble(
    AiChatMessage msg,
    OpenBookPalette palette,
    bool highContrast,
  ) {
    final isUser = msg.isUser;
    return Align(
      alignment: isUser ? Alignment.centerRight : Alignment.centerLeft,
      child: Container(
        constraints: const BoxConstraints(maxWidth: 346),
        padding: const EdgeInsets.all(11),
        decoration: BoxDecoration(
          color: isUser
              ? (highContrast ? Colors.black : palette.accent)
              : palette.surface,
          borderRadius: highContrast
              ? BorderRadius.zero
              : BorderRadius.circular(11),
          border: Border.all(
            color: isUser ? palette.accent : palette.border,
            width: 1,
          ),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            if (!isUser && msg.toolTraces.isNotEmpty) ...<Widget>[
              Wrap(
                spacing: 5,
                runSpacing: 5,
                children: msg.toolTraces.map((trace) {
                  return Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 6,
                      vertical: 2,
                    ),
                    decoration: BoxDecoration(
                      color: highContrast ? Colors.white : palette.surfaceMuted,
                      border: Border.all(color: palette.border),
                      borderRadius: highContrast
                          ? BorderRadius.zero
                          : BorderRadius.circular(5),
                    ),
                    child: Text(
                      '${trace.toolName} · ${trace.summary}',
                      style: TextStyle(
                        fontSize: 10.5,
                        fontWeight: FontWeight.w600,
                        color: palette.inkSecondary,
                      ),
                    ),
                  );
                }).toList(),
              ),
              const SizedBox(height: 8),
            ],
            Text(
              msg.content,
              style: TextStyle(
                fontSize: 13.5,
                height: 1.55,
                color: isUser ? palette.accentForeground : palette.ink,
              ),
            ),
            if (!isUser && msg.citations.isNotEmpty) ...<Widget>[
              const SizedBox(height: 9),
              Text(
                '书页引用（点击直达段落）',
                style: TextStyle(
                  fontSize: 10.5,
                  fontWeight: FontWeight.w700,
                  color: palette.inkSecondary,
                ),
              ),
              const SizedBox(height: 5),
              Wrap(
                spacing: 6,
                runSpacing: 6,
                children: msg.citations.map((c) {
                  return GestureDetector(
                    key: Key(
                      'citation_chip_${c.bookId}_${c.blockId ?? c.chapterId}',
                    ),
                    onTap: () => _jumpToCitation(c),
                    child: Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 8,
                        vertical: 4,
                      ),
                      decoration: BoxDecoration(
                        color: highContrast
                            ? Colors.white
                            : palette.surfaceMuted,
                        border: Border.all(
                          color: highContrast ? Colors.black : palette.accent,
                          width: 1,
                        ),
                        borderRadius: highContrast
                            ? BorderRadius.zero
                            : BorderRadius.circular(14),
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          Icon(
                            Icons.menu_book_outlined,
                            size: 12,
                            color: palette.accent,
                          ),
                          const SizedBox(width: 4),
                          Text(
                            c.displayLabel,
                            style: TextStyle(
                              fontSize: 11.5,
                              fontWeight: FontWeight.w700,
                              color: palette.accent,
                            ),
                          ),
                          const SizedBox(width: 3),
                          Icon(
                            Icons.north_east,
                            size: 11,
                            color: palette.accent,
                          ),
                        ],
                      ),
                    ),
                  );
                }).toList(),
              ),
            ],
            if (!isUser && msg.exportedFiles.isNotEmpty) ...<Widget>[
              const SizedBox(height: 9),
              ...msg.exportedFiles.map(
                (file) => _buildExportedFileCard(file, palette, highContrast),
              ),
            ],
          ],
        ),
      ),
    );
  }

  Widget _buildExportedFileCard(
    ExportedDocumentFile file,
    OpenBookPalette palette,
    bool highContrast,
  ) {
    return Container(
      margin: const EdgeInsets.only(top: 4),
      padding: const EdgeInsets.all(9),
      decoration: BoxDecoration(
        color: highContrast ? Colors.white : palette.surfaceMuted,
        border: Border.all(color: palette.border),
        borderRadius: highContrast
            ? BorderRadius.zero
            : BorderRadius.circular(8),
      ),
      child: Row(
        children: <Widget>[
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 3),
            decoration: BoxDecoration(
              color: palette.accent,
              borderRadius: highContrast
                  ? BorderRadius.zero
                  : BorderRadius.circular(4),
            ),
            child: Text(
              file.format.toUpperCase(),
              style: TextStyle(
                fontSize: 10,
                fontWeight: FontWeight.w700,
                color: palette.accentForeground,
              ),
            ),
          ),
          const SizedBox(width: 8),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text(
                  file.fileName,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontSize: 12.5,
                    fontWeight: FontWeight.w700,
                    color: palette.ink,
                  ),
                ),
                Text(
                  _formatBytes(file.sizeBytes),
                  style: TextStyle(fontSize: 11, color: palette.inkSecondary),
                ),
              ],
            ),
          ),
          OutlinedButton(
            key: Key('share_file_${file.fileName}'),
            onPressed: () => widget.documentService.shareExportedFile(file),
            style: OutlinedButton.styleFrom(
              padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
              minimumSize: Size.zero,
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
            ),
            child: const Text('分享/导出', style: TextStyle(fontSize: 11.5)),
          ),
        ],
      ),
    );
  }

  Widget _buildDeepResearchTab(OpenBookPalette palette, bool highContrast) {
    final cfg = widget.controller.aiConfig;
    final books = widget.controller.books;

    return ListView(
      padding: const EdgeInsets.fromLTRB(14, 12, 14, 28),
      children: <Widget>[
        _PanelCard(
          palette: palette,
          highContrast: highContrast,
          title: '多来源勾选（书籍 + 参考文档）',
          trailing: TextButton.icon(
            onPressed: _pickDocuments,
            icon: const Icon(Icons.upload_file_outlined, size: 16),
            label: const Text('添加文档', style: TextStyle(fontSize: 12)),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Wrap(
                spacing: 6,
                runSpacing: 6,
                children: <Widget>[
                  ...books.map((book) {
                    final selected = _selectedBookIds.contains(book.id);
                    return FilterChip(
                      key: Key('research_source_${book.id}'),
                      label: Text(
                        '《${book.title}》',
                        style: const TextStyle(fontSize: 12),
                      ),
                      selected: selected,
                      onSelected: (v) {
                        setState(() {
                          if (v) {
                            _selectedBookIds.add(book.id);
                          } else {
                            _selectedBookIds.remove(book.id);
                          }
                        });
                      },
                    );
                  }),
                  ..._attachments.map(
                    (att) => Chip(
                      label: Text(
                        att.fileName,
                        style: const TextStyle(fontSize: 11.5),
                      ),
                      onDeleted: () => setState(
                        () => _attachments.removeWhere((a) => a.id == att.id),
                      ),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 8),
              Row(
                children: <Widget>[
                  Expanded(
                    child: Text(
                      cfg.isAnyWebSearchConfigured
                          ? '允许结合已配置的联网搜索补充背景'
                          : '纯本地离线书库研读（可在 API 设置开启联网）',
                      style: TextStyle(
                        fontSize: 11.5,
                        color: palette.inkSecondary,
                      ),
                    ),
                  ),
                  Switch(
                    value:
                        _allowResearchWebSearch && cfg.isAnyWebSearchConfigured,
                    onChanged: cfg.isAnyWebSearchConfigured
                        ? (v) => setState(() => _allowResearchWebSearch = v)
                        : null,
                  ),
                ],
              ),
            ],
          ),
        ),
        const SizedBox(height: 10),
        _PanelCard(
          palette: palette,
          highContrast: highContrast,
          title: 'NotebookLM 风格研究主题与模板',
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Wrap(
                spacing: 6,
                runSpacing: 6,
                children: DeepResearchTemplate.values.map((tpl) {
                  final selected = _researchTemplate == tpl;
                  return ChoiceChip(
                    key: Key('research_tpl_${tpl.name}'),
                    label: Text(
                      tpl.label,
                      style: const TextStyle(fontSize: 12),
                    ),
                    selected: selected,
                    onSelected: (_) => setState(() => _researchTemplate = tpl),
                  );
                }).toList(),
              ),
              const SizedBox(height: 10),
              TextField(
                key: const Key('research_topic_input'),
                controller: _researchTopicController,
                style: TextStyle(fontSize: 13.5, color: palette.ink),
                decoration: const InputDecoration(
                  isDense: true,
                  labelText: '研究问题或概念主题',
                  hintText: '例如：比较不同著作中对「主体性」与「辩证法」的论述',
                ),
              ),
              const SizedBox(height: 10),
              SizedBox(
                width: double.infinity,
                child: FilledButton.icon(
                  key: const Key('start_research_button'),
                  onPressed: _researchRunning ? null : _startDeepResearch,
                  icon: const Icon(Icons.auto_stories_outlined, size: 17),
                  label: Text(_researchRunning ? '正在执行四阶段深度研究…' : '启动四阶段深度研究'),
                ),
              ),
              if (_researchError != null) ...<Widget>[
                const SizedBox(height: 8),
                Text(
                  _researchError!,
                  style: TextStyle(
                    fontSize: 12,
                    color: highContrast
                        ? Colors.black
                        : const Color(0xFFB3261E),
                  ),
                ),
              ],
            ],
          ),
        ),
        if (_researchProgress != null) ...<Widget>[
          const SizedBox(height: 10),
          _PanelCard(
            palette: palette,
            highContrast: highContrast,
            title: '四阶段研究进度',
            trailing: Text(
              '证据 ${_researchProgress!.evidenceCount} 条',
              style: TextStyle(
                fontSize: 11.5,
                fontWeight: FontWeight.w700,
                color: palette.accent,
              ),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                ...DeepResearchStage.values.map((stage) {
                  final done = _researchProgress!.completedStages.contains(
                    stage,
                  );
                  final active =
                      _researchProgress!.currentStage == stage && !done;
                  return Padding(
                    padding: const EdgeInsets.only(bottom: 5),
                    child: Row(
                      children: <Widget>[
                        Icon(
                          done
                              ? Icons.check_circle
                              : (active
                                    ? Icons.radio_button_checked
                                    : Icons.radio_button_unchecked),
                          size: 15,
                          color: (done || active)
                              ? palette.accent
                              : palette.inkSecondary,
                        ),
                        const SizedBox(width: 7),
                        Expanded(
                          child: Text(
                            stage.label,
                            style: TextStyle(
                              fontSize: 12.5,
                              fontWeight: (done || active)
                                  ? FontWeight.w700
                                  : FontWeight.w400,
                              color: palette.ink,
                            ),
                          ),
                        ),
                      ],
                    ),
                  );
                }),
                const SizedBox(height: 4),
                Text(
                  _researchProgress!.statusMessage,
                  style: TextStyle(fontSize: 11.5, color: palette.inkSecondary),
                ),
              ],
            ),
          ),
        ],
        if (_researchReport != null) ...<Widget>[
          const SizedBox(height: 10),
          _PanelCard(
            palette: palette,
            highContrast: highContrast,
            title: '结构化研究报告 · ${_researchReport!.template.label}',
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Wrap(
                  spacing: 6,
                  runSpacing: 6,
                  children: <Widget>[
                    OutlinedButton.icon(
                      key: const Key('export_report_md'),
                      onPressed: () => _exportReport('md'),
                      icon: const Icon(Icons.description_outlined, size: 14),
                      label: const Text(
                        '导出 .md',
                        style: TextStyle(fontSize: 11.5),
                      ),
                      style: OutlinedButton.styleFrom(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 9,
                          vertical: 5,
                        ),
                        minimumSize: Size.zero,
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      ),
                    ),
                    OutlinedButton.icon(
                      key: const Key('export_report_docx'),
                      onPressed: () => _exportReport('docx'),
                      icon: const Icon(Icons.article_outlined, size: 14),
                      label: const Text(
                        '导出 .docx',
                        style: TextStyle(fontSize: 11.5),
                      ),
                      style: OutlinedButton.styleFrom(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 9,
                          vertical: 5,
                        ),
                        minimumSize: Size.zero,
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      ),
                    ),
                    OutlinedButton.icon(
                      key: const Key('export_report_pdf'),
                      onPressed: () => _exportReport('pdf'),
                      icon: const Icon(Icons.picture_as_pdf_outlined, size: 14),
                      label: const Text(
                        '导出 .pdf',
                        style: TextStyle(fontSize: 11.5),
                      ),
                      style: OutlinedButton.styleFrom(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 9,
                          vertical: 5,
                        ),
                        minimumSize: Size.zero,
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      ),
                    ),
                  ],
                ),
                if (_lastExportedReportFile != null) ...<Widget>[
                  const SizedBox(height: 6),
                  _buildExportedFileCard(
                    _lastExportedReportFile!,
                    palette,
                    highContrast,
                  ),
                ],
                const SizedBox(height: 10),
                Container(height: 1, color: palette.border),
                const SizedBox(height: 10),
                _ReportMarkdownView(
                  markdown: _researchReport!.markdown,
                  palette: palette,
                ),
                if (_researchReport!.citations.isNotEmpty) ...<Widget>[
                  const SizedBox(height: 10),
                  Container(height: 1, color: palette.border),
                  const SizedBox(height: 8),
                  Text(
                    '报告引用书页（点击直达原书段落）',
                    style: TextStyle(
                      fontSize: 11.5,
                      fontWeight: FontWeight.w700,
                      color: palette.inkSecondary,
                    ),
                  ),
                  const SizedBox(height: 6),
                  Wrap(
                    spacing: 6,
                    runSpacing: 6,
                    children: _researchReport!.citations.map((c) {
                      return GestureDetector(
                        key: Key(
                          'report_citation_${c.bookId}_${c.blockId ?? c.chapterId}',
                        ),
                        onTap: () => _jumpToCitation(c),
                        child: Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 8,
                            vertical: 4,
                          ),
                          decoration: BoxDecoration(
                            color: highContrast
                                ? Colors.white
                                : palette.surfaceMuted,
                            border: Border.all(
                              color: highContrast
                                  ? Colors.black
                                  : palette.accent,
                            ),
                            borderRadius: highContrast
                                ? BorderRadius.zero
                                : BorderRadius.circular(14),
                          ),
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: <Widget>[
                              Icon(
                                Icons.menu_book_outlined,
                                size: 12,
                                color: palette.accent,
                              ),
                              const SizedBox(width: 4),
                              Text(
                                c.displayLabel,
                                style: TextStyle(
                                  fontSize: 11.5,
                                  fontWeight: FontWeight.w700,
                                  color: palette.accent,
                                ),
                              ),
                              const SizedBox(width: 3),
                              Icon(
                                Icons.north_east,
                                size: 11,
                                color: palette.accent,
                              ),
                            ],
                          ),
                        ),
                      );
                    }).toList(),
                  ),
                ],
              ],
            ),
          ),
        ],
      ],
    );
  }

  Widget _buildSettingsTab(OpenBookPalette palette, bool highContrast) {
    return ListView(
      padding: const EdgeInsets.fromLTRB(14, 12, 14, 28),
      children: <Widget>[
        _PanelCard(
          palette: palette,
          highContrast: highContrast,
          title: 'BYOK OpenAI 兼容模型配置（仅存设备本地）',
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Text(
                '密钥仅保存在手机本地 SharedPreferences，直接请求你填写的接口，不经任何第三方中转。',
                style: TextStyle(
                  fontSize: 12,
                  height: 1.45,
                  color: palette.inkSecondary,
                ),
              ),
              const SizedBox(height: 10),
              Wrap(
                spacing: 6,
                runSpacing: 6,
                children: AiProviderPreset.values.map((preset) {
                  return ChoiceChip(
                    key: Key('ai_preset_${preset.name}'),
                    label: Text(
                      preset.label,
                      style: const TextStyle(fontSize: 12),
                    ),
                    selected: _preset == preset,
                    onSelected: (_) {
                      setState(() {
                        if (_preset != preset) _apiKeyController.clear();
                        _preset = preset;
                        if (preset.defaultBaseUrl.isNotEmpty) {
                          _baseUrlController.text = preset.defaultBaseUrl;
                        }
                        if (preset.defaultModel.isNotEmpty) {
                          _modelController.text = preset.defaultModel;
                        }
                        _nativeSearchMode = preset.suggestedNativeSearch;
                      });
                    },
                  );
                }).toList(),
              ),
              const SizedBox(height: 12),
              TextField(
                key: const Key('ai_base_url_input'),
                controller: _baseUrlController,
                onChanged: (_) => _apiKeyController.clear(),
                decoration: const InputDecoration(
                  labelText: 'Base URL',
                  hintText: 'https://api.deepseek.com/v1',
                ),
              ),
              const SizedBox(height: 10),
              TextField(
                key: const Key('ai_model_input'),
                controller: _modelController,
                decoration: const InputDecoration(
                  labelText: 'Model',
                  hintText: 'deepseek-chat / gpt-4o-mini / qwen-plus',
                ),
              ),
              const SizedBox(height: 10),
              TextField(
                key: const Key('ai_api_key_input'),
                controller: _apiKeyController,
                obscureText: _obscureModelKey,
                decoration: InputDecoration(
                  labelText: 'Model API Key（仅本次会话）',
                  suffixIcon: IconButton(
                    icon: Icon(
                      _obscureModelKey
                          ? Icons.visibility_outlined
                          : Icons.visibility_off_outlined,
                      size: 18,
                    ),
                    onPressed: () =>
                        setState(() => _obscureModelKey = !_obscureModelKey),
                  ),
                ),
              ),
              const SizedBox(height: 12),
              Row(
                children: <Widget>[
                  Expanded(
                    child: OutlinedButton(
                      key: const Key('ai_test_connection_button'),
                      onPressed: _testingConnection ? null : _testAiConnection,
                      child: Text(_testingConnection ? '测试中…' : '测试连接'),
                    ),
                  ),
                  const SizedBox(width: 10),
                  Expanded(
                    child: FilledButton(
                      key: const Key('ai_save_config_button'),
                      onPressed: _saveAiConfig,
                      child: const Text('保存配置'),
                    ),
                  ),
                ],
              ),
              if (_connectionResult != null) ...<Widget>[
                const SizedBox(height: 8),
                Text(
                  _connectionResult!,
                  style: TextStyle(
                    fontSize: 12,
                    fontWeight: FontWeight.w600,
                    color: palette.ink,
                  ),
                ),
              ],
            ],
          ),
        ),
        const SizedBox(height: 12),
        _PanelCard(
          palette: palette,
          highContrast: highContrast,
          title: '模型原生联网选项（仅需一把模型 API Key）',
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Wrap(
                spacing: 6,
                runSpacing: 6,
                children: NativeWebSearchMode.values.map((mode) {
                  return ChoiceChip(
                    key: Key('native_search_${mode.name}'),
                    label: Text(
                      mode.label,
                      style: const TextStyle(fontSize: 11.5),
                    ),
                    selected: _nativeSearchMode == mode,
                    onSelected: (_) => setState(() => _nativeSearchMode = mode),
                  );
                }).toList(),
              ),
              if (_nativeSearchMode ==
                  NativeWebSearchMode.customJson) ...<Widget>[
                const SizedBox(height: 10),
                TextField(
                  key: const Key('custom_native_search_json_input'),
                  controller: _customSearchJsonController,
                  minLines: 2,
                  maxLines: 4,
                  decoration: const InputDecoration(
                    labelText: '自定义附加 JSON 参数',
                    hintText: '{"enable_search": true}',
                  ),
                ),
              ],
            ],
          ),
        ),
        const SizedBox(height: 12),
        _PanelCard(
          palette: palette,
          highContrast: highContrast,
          title: '可选独立搜索 API Key（仅填写后启用 web_search）',
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Text(
                '留空时不会向模型注入外接 web_search 工具，也不做免 Key 网页抓取。',
                style: TextStyle(fontSize: 12, color: palette.inkSecondary),
              ),
              const SizedBox(height: 8),
              Wrap(
                spacing: 6,
                runSpacing: 6,
                children: ExternalSearchProvider.values.map((provider) {
                  return ChoiceChip(
                    key: Key('ext_search_${provider.name}'),
                    label: Text(
                      provider.label,
                      style: const TextStyle(fontSize: 12),
                    ),
                    selected: _externalSearchProvider == provider,
                    onSelected: (_) => setState(() {
                      if (_externalSearchProvider != provider) {
                        _externalSearchKeyController.clear();
                      }
                      _externalSearchProvider = provider;
                    }),
                  );
                }).toList(),
              ),
              if (_externalSearchProvider !=
                  ExternalSearchProvider.none) ...<Widget>[
                const SizedBox(height: 10),
                TextField(
                  key: const Key('ext_search_key_input'),
                  controller: _externalSearchKeyController,
                  obscureText: _obscureSearchKey,
                  decoration: InputDecoration(
                    labelText:
                        '${_externalSearchProvider.label} Search API Key（仅本次会话）',
                    suffixIcon: IconButton(
                      icon: Icon(
                        _obscureSearchKey
                            ? Icons.visibility_outlined
                            : Icons.visibility_off_outlined,
                        size: 18,
                      ),
                      onPressed: () => setState(
                        () => _obscureSearchKey = !_obscureSearchKey,
                      ),
                    ),
                  ),
                ),
              ],
              const SizedBox(height: 12),
              SizedBox(
                width: double.infinity,
                child: FilledButton(
                  onPressed: _saveAiConfig,
                  child: const Text('保存联网与搜索设置'),
                ),
              ),
            ],
          ),
        ),
      ],
    );
  }

  String _formatBytes(int bytes) {
    if (bytes < 1024) return '$bytes B';
    if (bytes < 1024 * 1024) return '${(bytes / 1024).toStringAsFixed(1)} KB';
    return '${(bytes / (1024 * 1024)).toStringAsFixed(2)} MB';
  }
}

class _PanelCard extends StatelessWidget {
  const _PanelCard({
    required this.palette,
    required this.highContrast,
    required this.title,
    required this.child,
    this.trailing,
  });

  final OpenBookPalette palette;
  final bool highContrast;
  final String title;
  final Widget child;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: palette.surface,
        borderRadius: highContrast
            ? BorderRadius.zero
            : BorderRadius.circular(11),
        border: Border.all(color: palette.border, width: 1),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Row(
            children: <Widget>[
              Expanded(
                child: Text(
                  title,
                  style: TextStyle(
                    fontSize: 13.5,
                    fontWeight: FontWeight.w700,
                    color: palette.ink,
                  ),
                ),
              ),
              ?trailing,
            ],
          ),
          const SizedBox(height: 8),
          child,
        ],
      ),
    );
  }
}

class _ReportMarkdownView extends StatelessWidget {
  const _ReportMarkdownView({required this.markdown, required this.palette});

  final String markdown;
  final OpenBookPalette palette;

  @override
  Widget build(BuildContext context) {
    final lines = markdown.replaceAll('\r\n', '\n').split('\n');
    final children = <Widget>[];

    for (final raw in lines) {
      final line = raw.trim();
      if (line.isEmpty) {
        children.add(const SizedBox(height: 6));
      } else if (line.startsWith('# ')) {
        children.add(
          Padding(
            padding: const EdgeInsets.only(bottom: 6),
            child: Text(
              line.substring(2).trim(),
              style: TextStyle(
                fontSize: 16,
                fontWeight: FontWeight.w700,
                color: palette.ink,
              ),
            ),
          ),
        );
      } else if (line.startsWith('## ')) {
        children.add(
          Padding(
            padding: const EdgeInsets.only(top: 6, bottom: 4),
            child: Text(
              line.substring(3).trim(),
              style: TextStyle(
                fontSize: 14,
                fontWeight: FontWeight.w700,
                color: palette.accent,
              ),
            ),
          ),
        );
      } else if (line.startsWith('### ')) {
        children.add(
          Padding(
            padding: const EdgeInsets.only(top: 4, bottom: 3),
            child: Text(
              line.substring(4).trim(),
              style: TextStyle(
                fontSize: 13,
                fontWeight: FontWeight.w700,
                color: palette.ink,
              ),
            ),
          ),
        );
      } else if (line.startsWith('> ')) {
        children.add(
          Container(
            margin: const EdgeInsets.symmetric(vertical: 3),
            padding: const EdgeInsets.only(left: 9, top: 2, bottom: 2),
            decoration: BoxDecoration(
              border: Border(left: BorderSide(color: palette.accent, width: 2)),
            ),
            child: Text(
              line.substring(2).trim(),
              style: TextStyle(
                fontSize: 12.5,
                height: 1.5,
                color: palette.inkSecondary,
              ),
            ),
          ),
        );
      } else {
        children.add(
          Padding(
            padding: const EdgeInsets.only(bottom: 4),
            child: Text(
              line.replaceAll('**', ''),
              style: TextStyle(fontSize: 13, height: 1.55, color: palette.ink),
            ),
          ),
        );
      }
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: children,
    );
  }
}

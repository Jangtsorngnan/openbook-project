import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/ai_config.dart';
import '../models/book_models.dart';
import '../models/reader_models.dart';
import '../services/volume_key_service.dart';
import '../state/app_controller.dart';
import '../theme/app_theme.dart';
import 'ai_companion_screen.dart';

class ReaderScreen extends StatefulWidget {
  const ReaderScreen({
    super.key,
    required this.controller,
    required this.book,
    this.initialChapterId,
    this.initialBlockId,
    this.initialEdition,
    this.initialShowToolbar = true,
  });

  final AppController controller;
  final BookSummary book;
  final String? initialChapterId;
  final String? initialBlockId;
  final String? initialEdition;
  final bool initialShowToolbar;

  @override
  State<ReaderScreen> createState() => _ReaderScreenState();
}

class _ReaderScreenState extends State<ReaderScreen>
    with WidgetsBindingObserver {
  final GlobalKey<ScaffoldState> _scaffoldKey = GlobalKey<ScaffoldState>();
  final FocusNode _focusNode = FocusNode();
  final ScrollController _scrollController = ScrollController(
    keepScrollOffset: false,
  );

  late String _chapterId;
  late String _edition;
  late ChapterData _chapter;
  late List<ChapterSummary> _toc;
  late bool _showToolbar;

  final Set<String> _flippedBlockIds = <String>{};
  String? _highlightedBlockId;
  int _pageIndex = 0;
  int _totalPages = 1;
  double? _pendingOffset;
  bool _syncQueued = false;
  bool? _wasPaginated;
  int? _legacyPage;
  bool _settingsOpen = false;
  bool _foreground = true;
  bool? _volumeEnabledSent;
  Timer? _saveTimer;
  ReadingProgress? _lastPersisted;
  GlobalKey? _jumpKey;
  int _turnsSinceRefresh = 0;
  bool _flashingBlack = false;

  StreamSubscription<VolumeKeyDirection>? _volumeSub;

  @override
  void initState() {
    super.initState();
    _showToolbar = widget.initialShowToolbar;
    final saved = widget.controller.progressFor(widget.book.id);
    _lastPersisted = saved;

    _chapterId = _resolveInitialChapter(saved);
    _edition = _resolveInitialEdition(saved);
    _highlightedBlockId = widget.initialBlockId;
    _pageIndex =
        (widget.initialBlockId == null &&
            saved != null &&
            saved.chapterId == _chapterId &&
            saved.edition == _edition)
        ? saved.pageIndex
        : 0;

    if (widget.initialBlockId != null) {
      _jumpKey = GlobalKey();
    } else if (saved != null &&
        saved.chapterId == _chapterId &&
        saved.edition == _edition) {
      _pendingOffset = saved.scrollOffset > 0 ? saved.scrollOffset : null;
      if (_pendingOffset == null && _pageIndex > 0) _legacyPage = _pageIndex;
    }
    _loadTocAndChapter(saveProgress: false);
    WidgetsBinding.instance.addObserver(this);
    _scrollController.addListener(_scheduleScrollSync);
    _scheduleScrollSync();
    _volumeSub = VolumeKeyService.instance.events.listen((direction) {
      if (!mounted || !_canCaptureVolume) return;
      if (direction == VolumeKeyDirection.up) {
        _handlePreviousPage();
      } else {
        _handleNextPage();
      }
    });
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _saveTimer?.cancel();
    _persistProgress();
    _volumeSub?.cancel();
    VolumeKeyService.instance.setEnabled(false);
    _focusNode.dispose();
    _scrollController.dispose();
    super.dispose();
  }

  String _resolveInitialChapter(ReadingProgress? saved) {
    if (widget.initialChapterId != null &&
        widget.book.chapterIds.contains(widget.initialChapterId)) {
      return widget.initialChapterId!;
    }
    if (saved != null && widget.book.chapterIds.contains(saved.chapterId)) {
      return saved.chapterId;
    }
    return widget.book.startChapter;
  }

  String _resolveInitialEdition(ReadingProgress? saved) {
    if (widget.initialEdition != null &&
        widget.book.editions.contains(widget.initialEdition)) {
      return widget.initialEdition!;
    }
    if (saved != null &&
        saved.edition.isNotEmpty &&
        widget.book.editions.contains(saved.edition)) {
      return saved.edition;
    }
    return widget.book.defaultEdition;
  }

  bool get _canCaptureVolume =>
      _foreground &&
      !_settingsOpen &&
      (ModalRoute.of(context)?.isCurrent ?? true) &&
      !(_scaffoldKey.currentState?.isDrawerOpen ?? false) &&
      widget.controller.settings.einkMode &&
      widget.controller.settings.volumeKeysEnabled;

  void _syncVolumeKeyChannel() {
    final enabled = _canCaptureVolume;
    if (enabled == _volumeEnabledSent) return;
    _volumeEnabledSent = enabled;
    VolumeKeyService.instance.setEnabled(enabled);
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    _foreground = state == AppLifecycleState.resumed;
    _syncVolumeKeyChannel();
    if (!_foreground) _persistProgress();
  }

  double _step(ScrollPosition position) => position.viewportDimension * .8;

  // Layout after chapter, orientation and typography changes must finish before
  // restoring offsets. The scroll position, not estimated paragraph heights,
  // is the source of truth.
  void _scheduleScrollSync() {
    if (_syncQueued || !mounted) return;
    _syncQueued = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _syncQueued = false;
      if (!mounted || !_scrollController.hasClients) return;
      final pos = _scrollController.position;
      if (!pos.hasContentDimensions) return;
      if (_jumpKey?.currentContext != null) {
        Scrollable.ensureVisible(
          _jumpKey!.currentContext!,
          alignment: 0.15,
          duration: Duration.zero,
        );
        _jumpKey = null;
      } else {
        final pending = _pendingOffset;
        if (pending != null) {
          _pendingOffset = null;
          pos.jumpTo(pending.clamp(0.0, pos.maxScrollExtent).toDouble());
        } else if (_legacyPage != null) {
          // Migrate old whole-page progress approximately when no pixel offset exists.
          final legacyPage = _legacyPage!;
          _legacyPage = null;
          pos.jumpTo(
            (legacyPage * _step(pos))
                .clamp(0.0, pos.maxScrollExtent)
                .toDouble(),
          );
        }
      }
      final step = _step(pos);
      if (step <= 0) return;
      final total = (pos.maxScrollExtent / step).ceil() + 1;
      final index =
          pos.maxScrollExtent > 0 && pos.pixels >= pos.maxScrollExtent - .5
          ? total - 1
          : ((pos.pixels - .5).clamp(0.0, double.infinity) / step).ceil().clamp(
              0,
              total - 1,
            );
      if (_pageIndex != index || _totalPages != total) {
        setState(() {
          _pageIndex = index;
          _totalPages = total;
        });
      }
      _saveTimer?.cancel();
      if (_usePaginatedMode) {
        _persistProgress();
      } else {
        _saveTimer = Timer(const Duration(milliseconds: 200), () {
          if (mounted) _persistProgress();
        });
      }
    });
  }

  void _loadTocAndChapter({bool saveProgress = true}) {
    _toc = widget.controller.parser.listChapterSummaries(
      widget.book,
      edition: _edition,
    );
    _chapter = widget.controller.parser.loadChapter(
      widget.book,
      _chapterId,
      edition: _edition,
    );
    _flippedBlockIds.clear();
    if (saveProgress) {
      _persistProgress();
    }
  }

  void _selectChapter(String chapterId, {bool goLastPage = false}) {
    if (!widget.book.chapterIds.contains(chapterId)) return;
    _saveTimer?.cancel();
    setState(() {
      _chapterId = chapterId;
      _highlightedBlockId = null;
      _pageIndex = 0;
      _pendingOffset = goLastPage ? double.infinity : 0.0;
      _totalPages = 1;
      _jumpKey = null;
      _legacyPage = null;
      _chapter = widget.controller.parser.loadChapter(
        widget.book,
        _chapterId,
        edition: _edition,
      );
      _flippedBlockIds.clear();
    });
    _scheduleScrollSync();
  }

  void _selectEdition(String edition) {
    if (_edition == edition) return;
    setState(() {
      _edition = edition;
      _loadTocAndChapter(saveProgress: false);
      _pendingOffset = _scrollController.hasClients
          ? _scrollController.offset
          : 0.0;
    });
    _scheduleScrollSync();
  }

  void _persistProgress() {
    if (_pendingOffset != null || !_scrollController.hasClients) return;
    final offset = _scrollController.offset;
    final prev = _lastPersisted;
    if (prev != null &&
        prev.chapterId == _chapterId &&
        prev.edition == _edition &&
        prev.pageIndex == _pageIndex &&
        prev.blockId == _highlightedBlockId &&
        (prev.scrollOffset - offset).abs() < .5) {
      return;
    }
    final progress = ReadingProgress(
      bookId: widget.book.id,
      chapterId: _chapterId,
      edition: _edition,
      pageIndex: _pageIndex,
      scrollOffset: offset,
      blockId: _highlightedBlockId,
      updatedAt: DateTime.now(),
    );
    _lastPersisted = progress;
    widget.controller.saveReadingProgress(progress, notify: false);
  }

  bool get _usePaginatedMode {
    final s = widget.controller.settings;
    return s.einkMode && s.einkPaginated;
  }

  int get _currentChapterIndex => widget.book.chapterIds.indexOf(_chapterId);

  void _handleNextPage() => _turnPage(1);

  void _handlePreviousPage() => _turnPage(-1);

  void _turnPage(int direction) {
    if (!_scrollController.hasClients || _pendingOffset != null) return;
    final pos = _scrollController.position;
    if (!pos.hasContentDimensions) return;
    final edge = direction > 0
        ? pos.pixels >= pos.maxScrollExtent - .5
        : pos.pixels <= .5;
    if (edge && _usePaginatedMode) {
      final next = _currentChapterIndex + direction;
      if (next >= 0 && next < widget.book.chapterIds.length) {
        _selectChapter(widget.book.chapterIds[next], goLastPage: direction < 0);
        _onEinkPageTurned();
      } else {
        _showBriefMessage(direction > 0 ? '已是本书最后一页' : '已是本书第一页');
      }
      return;
    }
    final step = widget.controller.settings.einkMode ? _step(pos) : 360.0;
    final target = (pos.pixels + direction * step).clamp(
      0.0,
      pos.maxScrollExtent,
    );
    if (target == pos.pixels) return;
    setState(() => _highlightedBlockId = null);
    pos.jumpTo(target.toDouble());
    if (_usePaginatedMode) _onEinkPageTurned();
    _scheduleScrollSync();
  }

  void _onEinkPageTurned() {
    final interval = widget.controller.settings.einkFullRefreshEvery;
    if (!widget.controller.settings.einkMode || interval <= 0) return;
    _turnsSinceRefresh++;
    if (_turnsSinceRefresh >= interval) {
      _turnsSinceRefresh = 0;
      _triggerFullRefreshFlash();
    }
  }

  Future<void> _triggerFullRefreshFlash() async {
    if (!mounted || _flashingBlack) return;
    setState(() => _flashingBlack = true);
    await Future<void>.delayed(const Duration(milliseconds: 80));
    if (!mounted) return;
    setState(() => _flashingBlack = false);
  }

  void _showBriefMessage(String msg) {
    if (!mounted) return;
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(
        SnackBar(
          content: Text(msg),
          duration: const Duration(milliseconds: 1200),
        ),
      );
  }

  Future<void> _copyBilingualBlock(TextBlock block) async {
    final parts = <String>[
      if (block.hasTranslation) block.translatedText!,
      if (block.sourceText.isNotEmpty) block.sourceText,
    ];
    final text = parts.join('\n');
    if (text.isEmpty) return;
    await Clipboard.setData(ClipboardData(text: text));
    _showBriefMessage('已复制双语段落');
  }

  Future<void> _openAiCompanion({TextBlock? selectedBlock}) async {
    if (!widget.controller.aiConfig.enabled) return;
    final jump = await Navigator.of(context).push<CitationJumpTarget>(
      OpenBookTheme.route<CitationJumpTarget>(
        einkMode: widget.controller.settings.einkMode,
        builder: (_) => AiCompanionScreen(
          controller: widget.controller,
          currentBook: widget.book,
          currentChapterId: _chapterId,
          initialSelectedBlock: selectedBlock,
        ),
      ),
    );
    if (jump == null || !mounted) return;
    _applyCitationJump(jump);
  }

  void _applyCitationJump(CitationJumpTarget target) {
    if (target.bookId == widget.book.id) {
      final nextChapter = widget.book.chapterIds.contains(target.chapterId)
          ? target.chapterId
          : _chapterId;
      _saveTimer?.cancel();
      setState(() {
        _chapterId = nextChapter;
        _highlightedBlockId = target.blockId;
        _pendingOffset = target.blockId == null ? 0.0 : null;
        _legacyPage = null;
        _jumpKey = target.blockId != null ? GlobalKey() : null;
        _chapter = widget.controller.parser.loadChapter(
          widget.book,
          _chapterId,
          edition: _edition,
        );
        _flippedBlockIds.clear();
      });
      _scheduleScrollSync();
      return;
    }

    final otherBook = widget.controller.books
        .where((b) => b.id == target.bookId)
        .firstOrNull;
    if (otherBook == null) return;
    Navigator.of(context).push(
      OpenBookTheme.route<void>(
        einkMode: widget.controller.settings.einkMode,
        builder: (_) => ReaderScreen(
          controller: widget.controller,
          book: otherBook,
          initialChapterId: target.chapterId,
          initialBlockId: target.blockId,
        ),
      ),
    );
  }

  Future<void> _showBlockActionSheet(TextBlock block) async {
    final eink = widget.controller.settings.einkMode;
    final palette = OpenBookPalette.resolve(context, einkMode: eink);
    _settingsOpen = true;
    _syncVolumeKeyChannel();
    await showModalBottomSheet<void>(
      context: context,
      backgroundColor: palette.surface,
      shape: RoundedRectangleBorder(
        borderRadius: eink
            ? BorderRadius.zero
            : const BorderRadius.vertical(top: Radius.circular(14)),
        side: BorderSide(color: palette.border),
      ),
      builder: (ctx) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            ListTile(
              key: const Key('block_ask_ai_action'),
              leading: Icon(Icons.auto_awesome_outlined, color: palette.accent),
              title: Text(
                '问 AI 解读此段（${block.id}）',
                style: TextStyle(
                  fontSize: 14.5,
                  fontWeight: FontWeight.w600,
                  color: palette.ink,
                ),
              ),
              onTap: () {
                Navigator.of(ctx).pop();
                _openAiCompanion(selectedBlock: block);
              },
            ),
            ListTile(
              key: const Key('block_copy_action'),
              leading: Icon(Icons.copy_outlined, color: palette.ink),
              title: Text(
                '复制双语段落',
                style: TextStyle(fontSize: 14.5, color: palette.ink),
              ),
              onTap: () {
                Navigator.of(ctx).pop();
                _copyBilingualBlock(block);
              },
            ),
          ],
        ),
      ),
    );
    _settingsOpen = false;
    if (mounted) _syncVolumeKeyChannel();
  }

  KeyEventResult _handleKeyEvent(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    final key = event.logicalKey;
    final volumeEnabled = _canCaptureVolume;

    if (volumeEnabled && key == LogicalKeyboardKey.audioVolumeUp) {
      _handlePreviousPage();
      return KeyEventResult.handled;
    }
    if (volumeEnabled && key == LogicalKeyboardKey.audioVolumeDown) {
      _handleNextPage();
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.arrowRight ||
        key == LogicalKeyboardKey.pageDown) {
      _handleNextPage();
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.arrowLeft ||
        key == LogicalKeyboardKey.pageUp) {
      _handlePreviousPage();
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: widget.controller,
      builder: (context, _) {
        final ctrl = widget.controller;
        final settings = ctrl.settings;
        final eink = settings.einkMode;
        final palette = OpenBookPalette.resolve(context, einkMode: eink);
        if (_wasPaginated != null &&
            _wasPaginated != _usePaginatedMode &&
            _scrollController.hasClients &&
            _pendingOffset == null) {
          _pendingOffset = _scrollController.offset;
          _scheduleScrollSync();
        }
        _wasPaginated = _usePaginatedMode;
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted) _syncVolumeKeyChannel();
        });

        return Focus(
          focusNode: _focusNode,
          autofocus: true,
          onKeyEvent: _handleKeyEvent,
          child: Stack(
            children: <Widget>[
              Scaffold(
                key: _scaffoldKey,
                drawer: _buildTocDrawer(palette, eink),
                onDrawerChanged: (_) => _syncVolumeKeyChannel(),
                backgroundColor: palette.background,
                appBar: _showToolbar
                    ? AppBar(
                        titleSpacing: 0,
                        leading: IconButton(
                          icon: const Icon(Icons.arrow_back),
                          onPressed: () {
                            _persistProgress();
                            Navigator.of(context).pop();
                          },
                        ),
                        title: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            Text(
                              widget.book.title,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontSize: 15.5,
                                fontWeight: FontWeight.w700,
                                color: palette.ink,
                              ),
                            ),
                            Text(
                              _chapter.title,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontSize: 11.5,
                                color: palette.inkSecondary,
                              ),
                            ),
                          ],
                        ),
                        actions: <Widget>[
                          if (ctrl.aiConfig.enabled)
                            IconButton(
                              key: const Key('reader_ai_button'),
                              tooltip: 'AI 伴读与深度研究',
                              icon: const Icon(Icons.auto_awesome_outlined),
                              onPressed: () => _openAiCompanion(),
                            ),
                          IconButton(
                            key: const Key('reader_toc_button'),
                            tooltip: '章节目录',
                            icon: const Icon(Icons.format_list_bulleted),
                            onPressed: () =>
                                _scaffoldKey.currentState?.openDrawer(),
                          ),
                          IconButton(
                            key: const Key('reader_settings_button'),
                            tooltip: '阅读与墨水屏设置',
                            icon: const Icon(Icons.tune),
                            onPressed: () => _showSettingsSheet(context),
                          ),
                        ],
                        bottom: PreferredSize(
                          preferredSize: const Size.fromHeight(1),
                          child: Container(height: 1, color: palette.border),
                        ),
                      )
                    : null,
                body: SafeArea(
                  top: !_showToolbar,
                  child: Column(
                    children: <Widget>[
                      Expanded(
                        child: _usePaginatedMode
                            ? _buildPaginatedBody(settings, palette, eink)
                            : _buildScrollBody(settings, palette, eink),
                      ),
                      if (_showToolbar)
                        _buildBottomControlBar(ctrl, settings, palette, eink),
                    ],
                  ),
                ),
              ),
              if (_flashingBlack)
                const Positioned.fill(
                  child: IgnorePointer(child: ColoredBox(color: Colors.black)),
                ),
            ],
          ),
        );
      },
    );
  }

  Widget _buildPaginatedBody(
    AppSettings settings,
    OpenBookPalette palette,
    bool eink,
  ) {
    return LayoutBuilder(
      builder: (context, constraints) {
        final sideBySide = constraints.maxWidth >= 680;
        if (_pendingOffset != null) _scheduleScrollSync();
        return GestureDetector(
          key: const Key('eink_tap_area'),
          behavior: HitTestBehavior.opaque,
          onTapUp: (details) {
            final ratio = details.localPosition.dx / constraints.maxWidth;
            if (ratio < 0.30) {
              _handlePreviousPage();
            } else if (ratio > 0.70) {
              _handleNextPage();
            } else {
              setState(() => _showToolbar = !_showToolbar);
            }
          },
          child: Column(
            children: <Widget>[
              Expanded(
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(20, 14, 20, 8),
                  child: NotificationListener<ScrollMetricsNotification>(
                    onNotification: (_) {
                      _scheduleScrollSync();
                      return false;
                    },
                    child: SingleChildScrollView(
                      controller: _scrollController,
                      physics: const NeverScrollableScrollPhysics(),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: _chapter.blocks
                            .map(
                              (block) => _buildBlockItem(
                                block: block,
                                settings: settings,
                                palette: palette,
                                eink: eink,
                                sideBySide: sideBySide,
                              ),
                            )
                            .toList(),
                      ),
                    ),
                  ),
                ),
              ),
              Container(
                height: 36,
                padding: const EdgeInsets.symmetric(horizontal: 14),
                decoration: BoxDecoration(
                  color: palette.background,
                  border: Border(
                    top: BorderSide(color: palette.border, width: 1),
                  ),
                ),
                child: Row(
                  children: <Widget>[
                    GestureDetector(
                      key: const Key('prev_page_button'),
                      onTap: _handlePreviousPage,
                      child: Padding(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 6,
                          vertical: 4,
                        ),
                        child: Text(
                          '‹ 上页',
                          style: TextStyle(
                            fontSize: 12,
                            fontWeight: FontWeight.w700,
                            color: palette.ink,
                          ),
                        ),
                      ),
                    ),
                    Expanded(
                      child: Text(
                        '第 ${_pageIndex + 1} / $_totalPages 页 · ${_chapter.title}',
                        key: const Key('eink_page_indicator'),
                        textAlign: TextAlign.center,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontSize: 12,
                          fontWeight: FontWeight.w700,
                          color: palette.ink,
                        ),
                      ),
                    ),
                    GestureDetector(
                      key: const Key('next_page_button'),
                      onTap: _handleNextPage,
                      child: Padding(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 6,
                          vertical: 4,
                        ),
                        child: Text(
                          '下页 ›',
                          style: TextStyle(
                            fontSize: 12,
                            fontWeight: FontWeight.w700,
                            color: palette.ink,
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        );
      },
    );
  }

  Widget _buildScrollBody(
    AppSettings settings,
    OpenBookPalette palette,
    bool eink,
  ) {
    return LayoutBuilder(
      builder: (context, constraints) {
        final sideBySide = constraints.maxWidth >= 680;
        if (_pendingOffset != null) _scheduleScrollSync();
        return GestureDetector(
          behavior: HitTestBehavior.translucent,
          onTap: () => setState(() => _showToolbar = !_showToolbar),
          child: NotificationListener<ScrollMetricsNotification>(
            onNotification: (_) {
              _scheduleScrollSync();
              return false;
            },
            child: SingleChildScrollView(
              controller: _scrollController,
              physics: eink
                  ? const ClampingScrollPhysics()
                  : const BouncingScrollPhysics(),
              padding: const EdgeInsets.fromLTRB(20, 18, 20, 32),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  ..._chapter.blocks.map(
                    (block) => _buildBlockItem(
                      block: block,
                      settings: settings,
                      palette: palette,
                      eink: eink,
                      sideBySide: sideBySide,
                    ),
                  ),
                  const SizedBox(height: 16),
                  Container(height: 1, color: palette.border),
                  const SizedBox(height: 14),
                  Row(
                    children: <Widget>[
                      Expanded(
                        child: OutlinedButton.icon(
                          onPressed: _currentChapterIndex > 0
                              ? () => _selectChapter(
                                  widget.book.chapterIds[_currentChapterIndex -
                                      1],
                                )
                              : null,
                          icon: const Icon(Icons.chevron_left, size: 18),
                          label: const Text('上一章'),
                        ),
                      ),
                      const SizedBox(width: 12),
                      Expanded(
                        child: OutlinedButton.icon(
                          onPressed:
                              _currentChapterIndex + 1 <
                                  widget.book.chapterIds.length
                              ? () => _selectChapter(
                                  widget.book.chapterIds[_currentChapterIndex +
                                      1],
                                )
                              : null,
                          icon: const Icon(Icons.chevron_right, size: 18),
                          label: const Text('下一章'),
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _buildBlockItem({
    required TextBlock block,
    required AppSettings settings,
    required OpenBookPalette palette,
    required bool eink,
    required bool sideBySide,
  }) {
    if (block.kind == BlockKind.gap) {
      return const SizedBox(height: 22);
    }

    final isHighlighted = _highlightedBlockId == block.id;
    final isFlipped = _flippedBlockIds.contains(block.id);

    Widget content;
    if (block.kind == BlockKind.figure) {
      content = _buildFigureBlock(block, palette, eink);
    } else {
      content = _buildTextBlock(
        block: block,
        settings: settings,
        palette: palette,
        eink: eink,
        sideBySide: sideBySide,
        isFlipped: isFlipped,
      );
    }

    if (block.kind == BlockKind.quote) {
      content = Container(
        padding: const EdgeInsets.only(left: 12, top: 2, bottom: 2),
        decoration: BoxDecoration(
          border: Border(
            left: BorderSide(
              color: eink ? Colors.black : palette.accent,
              width: 2.5,
            ),
          ),
        ),
        child: content,
      );
    } else if (block.kind == BlockKind.table) {
      content = Container(
        padding: const EdgeInsets.all(10),
        decoration: BoxDecoration(
          color: eink ? Colors.white : palette.surfaceMuted,
          border: Border.all(color: palette.border, width: 1),
        ),
        child: content,
      );
    }

    if (isHighlighted) {
      content = Container(
        padding: const EdgeInsets.all(8),
        decoration: BoxDecoration(
          color: eink
              ? Colors.white
              : palette.highlightBg.withValues(alpha: 0.35),
          border: Border.all(
            color: eink ? Colors.black : palette.accent,
            width: eink ? 2 : 1.5,
          ),
        ),
        child: content,
      );
    }

    return Padding(
      key: _highlightedBlockId == block.id ? _jumpKey : null,
      padding: EdgeInsets.only(
        bottom: block.kind == BlockKind.heading ? 18 : 14,
      ),
      child: GestureDetector(
        onLongPress: () => widget.controller.aiConfig.enabled
            ? _showBlockActionSheet(block)
            : _copyBilingualBlock(block),
        // Paginated e-ink must turn on the first tap; a nested double-tap
        // recognizer wins the gesture arena and delays/drops that turn.
        // The inline translation/original tag still switches individual blocks.
        onDoubleTap:
            !_usePaginatedMode &&
                block.hasTranslation &&
                settings.readingMode != ReadingMode.bilingual
            ? () {
                setState(() {
                  if (_flippedBlockIds.contains(block.id)) {
                    _flippedBlockIds.remove(block.id);
                  } else {
                    _flippedBlockIds.add(block.id);
                  }
                });
              }
            : null,
        child: content,
      ),
    );
  }

  Widget _buildFigureBlock(
    TextBlock block,
    OpenBookPalette palette,
    bool eink,
  ) {
    final file = widget.controller.parser.resolveAssetFile(
      widget.book.dirPath,
      block.asset,
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.center,
      children: <Widget>[
        if (file != null)
          Container(
            decoration: BoxDecoration(
              border: Border.all(color: palette.border, width: 1),
            ),
            child: ColorFiltered(
              colorFilter: eink
                  ? const ColorFilter.matrix(<double>[
                      0.2126,
                      0.7152,
                      0.0722,
                      0,
                      0,
                      0.2126,
                      0.7152,
                      0.0722,
                      0,
                      0,
                      0.2126,
                      0.7152,
                      0.0722,
                      0,
                      0,
                      0,
                      0,
                      0,
                      1,
                      0,
                    ])
                  : const ColorFilter.mode(Colors.transparent, BlendMode.dst),
              child: Image.file(file, height: 180, fit: BoxFit.contain),
            ),
          )
        else
          Container(
            height: 80,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              border: Border.all(color: palette.border, width: 1),
            ),
            child: Text(
              '插图资源：${block.asset ?? "未知"}',
              style: TextStyle(fontSize: 12, color: palette.inkSecondary),
            ),
          ),
        if (block.caption != null && block.caption!.isNotEmpty) ...<Widget>[
          const SizedBox(height: 6),
          Text(
            block.caption!,
            textAlign: TextAlign.center,
            style: TextStyle(fontSize: 12.5, color: palette.inkSecondary),
          ),
        ],
      ],
    );
  }

  Widget _buildTextBlock({
    required TextBlock block,
    required AppSettings settings,
    required OpenBookPalette palette,
    required bool eink,
    required bool sideBySide,
    required bool isFlipped,
  }) {
    final isHeading = block.kind == BlockKind.heading;
    final baseSize = isHeading
        ? settings.fontSize + (block.level <= 1 ? 6 : 3)
        : (block.kind == BlockKind.note || block.kind == BlockKind.caption)
        ? (settings.fontSize - 2).clamp(12.0, 26.0)
        : settings.fontSize;

    final primaryStyle = TextStyle(
      fontSize: baseSize,
      height: settings.lineHeight,
      fontWeight: isHeading ? FontWeight.w700 : FontWeight.w400,
      color: palette.ink,
    );

    final secondaryStyle = TextStyle(
      fontSize: (baseSize - 1.5).clamp(12.0, 26.0),
      height: settings.lineHeight,
      fontWeight: isHeading ? FontWeight.w600 : FontWeight.w400,
      color: eink ? Colors.black : palette.inkSecondary,
      fontStyle: isHeading ? FontStyle.normal : FontStyle.normal,
    );

    Widget wrapHeadingRule(Widget child) {
      if (!isHeading || block.level > 1) return child;
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          child,
          const SizedBox(height: 8),
          Container(height: eink ? 1.5 : 1, color: palette.border),
        ],
      );
    }

    switch (settings.readingMode) {
      case ReadingMode.translation:
        final text = isFlipped ? block.sourceText : block.displayTranslation;
        return wrapHeadingRule(
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Expanded(child: Text(text, style: primaryStyle)),
              if (block.hasTranslation && !isHeading)
                _InlineFlipTag(
                  label: isFlipped ? '译' : '原',
                  eink: eink,
                  onTap: () {
                    setState(() {
                      if (isFlipped) {
                        _flippedBlockIds.remove(block.id);
                      } else {
                        _flippedBlockIds.add(block.id);
                      }
                    });
                  },
                ),
            ],
          ),
        );
      case ReadingMode.original:
        final text = isFlipped ? block.displayTranslation : block.sourceText;
        return wrapHeadingRule(
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Expanded(child: Text(text, style: primaryStyle)),
              if (block.hasTranslation && !isHeading)
                _InlineFlipTag(
                  label: isFlipped ? '原' : '译',
                  eink: eink,
                  onTap: () {
                    setState(() {
                      if (isFlipped) {
                        _flippedBlockIds.remove(block.id);
                      } else {
                        _flippedBlockIds.add(block.id);
                      }
                    });
                  },
                ),
            ],
          ),
        );
      case ReadingMode.bilingual:
        if (!block.hasTranslation || block.translatedText == block.sourceText) {
          return wrapHeadingRule(
            Text(block.displayTranslation, style: primaryStyle),
          );
        }
        if (sideBySide) {
          return wrapHeadingRule(
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Expanded(
                  child: Text(block.displayTranslation, style: primaryStyle),
                ),
                const SizedBox(width: 20),
                Expanded(child: Text(block.sourceText, style: secondaryStyle)),
              ],
            ),
          );
        }
        return wrapHeadingRule(
          Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Text(block.displayTranslation, style: primaryStyle),
              const SizedBox(height: 5),
              Container(
                padding: EdgeInsets.only(left: eink ? 8 : 0),
                decoration: eink
                    ? const BoxDecoration(
                        border: Border(
                          left: BorderSide(color: Colors.black, width: 1),
                        ),
                      )
                    : null,
                child: Text(block.sourceText, style: secondaryStyle),
              ),
            ],
          ),
        );
    }
  }

  Widget _buildBottomControlBar(
    AppController ctrl,
    AppSettings settings,
    OpenBookPalette palette,
    bool eink,
  ) {
    Widget modeBtn(ReadingMode target, String label) {
      final selected = settings.readingMode == target;
      return GestureDetector(
        key: Key('reading_mode_${target.name}'),
        onTap: () =>
            ctrl.updateSettings(settings.copyWith(readingMode: target)),
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
          decoration: BoxDecoration(
            color: selected ? palette.accent : palette.surface,
            border: Border.all(
              color: selected ? palette.accent : palette.border,
              width: 1,
            ),
            borderRadius: eink ? BorderRadius.zero : BorderRadius.circular(6),
          ),
          child: Text(
            label,
            style: TextStyle(
              fontSize: 12,
              fontWeight: FontWeight.w700,
              color: selected ? palette.accentForeground : palette.ink,
            ),
          ),
        ),
      );
    }

    return Container(
      padding: const EdgeInsets.fromLTRB(12, 8, 12, 8),
      decoration: BoxDecoration(
        color: palette.surface,
        border: Border(top: BorderSide(color: palette.border, width: 1)),
      ),
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: Row(
          children: <Widget>[
            modeBtn(ReadingMode.translation, '译文'),
            const SizedBox(width: 4),
            modeBtn(ReadingMode.bilingual, '双语'),
            const SizedBox(width: 4),
            modeBtn(ReadingMode.original, '原文'),
            const SizedBox(width: 6),
            if (widget.book.editions.isNotEmpty) ...<Widget>[
              PopupMenuButton<String>(
                key: const Key('edition_selector_button'),
                initialValue: _edition,
                onSelected: _selectEdition,
                itemBuilder: (_) => widget.book.editions
                    .map(
                      (ed) => PopupMenuItem<String>(
                        value: ed,
                        child: Text('版次 $ed'),
                      ),
                    )
                    .toList(),
                child: Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 7,
                    vertical: 6,
                  ),
                  decoration: BoxDecoration(
                    border: Border.all(color: palette.border, width: 1),
                    borderRadius: eink
                        ? BorderRadius.zero
                        : BorderRadius.circular(6),
                  ),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Text(
                        _edition.isNotEmpty ? _edition : '原文',
                        style: TextStyle(
                          fontSize: 12,
                          fontWeight: FontWeight.w700,
                          color: palette.ink,
                        ),
                      ),
                      Icon(Icons.arrow_drop_down, size: 15, color: palette.ink),
                    ],
                  ),
                ),
              ),
              const SizedBox(width: 6),
            ],
            GestureDetector(
              onTap: () => ctrl.updateSettings(
                settings.copyWith(
                  fontSize: (settings.fontSize - 1).clamp(14.0, 28.0),
                ),
              ),
              child: Container(
                padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 6),
                decoration: BoxDecoration(
                  border: Border.all(color: palette.border),
                  borderRadius: eink
                      ? BorderRadius.zero
                      : BorderRadius.circular(6),
                ),
                child: Text(
                  'A-',
                  style: TextStyle(
                    fontSize: 12,
                    fontWeight: FontWeight.w700,
                    color: palette.ink,
                  ),
                ),
              ),
            ),
            const SizedBox(width: 4),
            GestureDetector(
              onTap: () => ctrl.updateSettings(
                settings.copyWith(
                  fontSize: (settings.fontSize + 1).clamp(14.0, 28.0),
                ),
              ),
              child: Container(
                padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 6),
                decoration: BoxDecoration(
                  border: Border.all(color: palette.border),
                  borderRadius: eink
                      ? BorderRadius.zero
                      : BorderRadius.circular(6),
                ),
                child: Text(
                  'A+',
                  style: TextStyle(
                    fontSize: 12,
                    fontWeight: FontWeight.w700,
                    color: palette.ink,
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildTocDrawer(OpenBookPalette palette, bool eink) {
    return Drawer(
      child: SafeArea(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Container(
              padding: const EdgeInsets.all(16),
              decoration: BoxDecoration(
                border: Border(bottom: BorderSide(color: palette.border)),
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text(
                    widget.book.title,
                    style: TextStyle(
                      fontSize: 16,
                      fontWeight: FontWeight.w700,
                      color: palette.ink,
                    ),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    [
                      if (widget.book.author.isNotEmpty) widget.book.author,
                      '共 ${_toc.length} 章',
                      if (_edition.isNotEmpty) '版次 $_edition',
                    ].join(' · '),
                    style: TextStyle(fontSize: 12, color: palette.inkSecondary),
                  ),
                ],
              ),
            ),
            Expanded(
              child: ListView.separated(
                itemCount: _toc.length,
                separatorBuilder: (_, _) => Container(
                  height: 1,
                  color: palette.border.withValues(alpha: eink ? 1 : 0.5),
                ),
                itemBuilder: (context, index) {
                  final item = _toc[index];
                  final selected = item.id == _chapterId;
                  return ListTile(
                    selected: selected,
                    selectedTileColor: eink
                        ? Colors.black
                        : palette.accent.withValues(alpha: 0.12),
                    title: Text(
                      item.title,
                      style: TextStyle(
                        fontSize: 14,
                        fontWeight: selected
                            ? FontWeight.w700
                            : FontWeight.w400,
                        color: selected && eink ? Colors.white : palette.ink,
                      ),
                    ),
                    subtitle: Text(
                      item.id,
                      style: TextStyle(
                        fontSize: 11.5,
                        color: selected && eink
                            ? Colors.white
                            : palette.inkSecondary,
                      ),
                    ),
                    onTap: () {
                      Navigator.of(context).pop();
                      _selectChapter(item.id);
                    },
                  );
                },
              ),
            ),
          ],
        ),
      ),
    );
  }

  Future<void> _showSettingsSheet(BuildContext context) async {
    _settingsOpen = true;
    _syncVolumeKeyChannel();
    await showModalBottomSheet<void>(
      context: context,
      backgroundColor: OpenBookPalette.resolve(
        context,
        einkMode: widget.controller.settings.einkMode,
      ).surface,
      shape: RoundedRectangleBorder(
        borderRadius: widget.controller.settings.einkMode
            ? BorderRadius.zero
            : const BorderRadius.vertical(top: Radius.circular(16)),
        side: BorderSide(
          color: OpenBookPalette.resolve(
            context,
            einkMode: widget.controller.settings.einkMode,
          ).border,
        ),
      ),
      builder: (_) {
        return ListenableBuilder(
          listenable: widget.controller,
          builder: (context, _) {
            final ctrl = widget.controller;
            final s = ctrl.settings;
            final eink = s.einkMode;
            final palette = OpenBookPalette.resolve(context, einkMode: eink);

            return SafeArea(
              child: Padding(
                padding: const EdgeInsets.fromLTRB(18, 14, 18, 18),
                child: SingleChildScrollView(
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Row(
                        mainAxisAlignment: MainAxisAlignment.spaceBetween,
                        children: <Widget>[
                          Text(
                            '阅读与软件墨水屏设置',
                            style: TextStyle(
                              fontSize: 16,
                              fontWeight: FontWeight.w700,
                              color: palette.ink,
                            ),
                          ),
                          if (eink)
                            OutlinedButton(
                              onPressed: () {
                                Navigator.of(context).pop();
                                _triggerFullRefreshFlash();
                              },
                              child: const Text('立即全刷'),
                            ),
                        ],
                      ),
                      const SizedBox(height: 12),
                      Row(
                        children: <Widget>[
                          SizedBox(
                            width: 68,
                            child: Text(
                              '字号 ${s.fontSize.round()}',
                              style: TextStyle(
                                fontSize: 13,
                                color: palette.ink,
                              ),
                            ),
                          ),
                          Expanded(
                            child: Slider(
                              value: s.fontSize,
                              min: 14,
                              max: 28,
                              divisions: 14,
                              onChanged: (v) =>
                                  ctrl.updateSettings(s.copyWith(fontSize: v)),
                            ),
                          ),
                        ],
                      ),
                      Row(
                        children: <Widget>[
                          SizedBox(
                            width: 68,
                            child: Text(
                              '行距 ${s.lineHeight.toStringAsFixed(2)}',
                              style: TextStyle(
                                fontSize: 13,
                                color: palette.ink,
                              ),
                            ),
                          ),
                          Expanded(
                            child: Slider(
                              value: s.lineHeight,
                              min: 1.3,
                              max: 2.2,
                              divisions: 18,
                              onChanged: (v) => ctrl.updateSettings(
                                s.copyWith(lineHeight: v),
                              ),
                            ),
                          ),
                        ],
                      ),
                      const Divider(),
                      SwitchListTile(
                        contentPadding: EdgeInsets.zero,
                        title: const Text('软件墨水屏模式'),
                        subtitle: const Text('纯白底黑字、1px 边框、零动画零水波纹'),
                        value: s.einkMode,
                        onChanged: (_) => ctrl.toggleEinkMode(),
                      ),
                      if (eink) ...<Widget>[
                        SwitchListTile(
                          contentPadding: EdgeInsets.zero,
                          title: const Text('墨水屏点击分页阅读'),
                          subtitle: const Text(
                            '左右点按瞬移约 80% 可读屏高，保留 20% 重叠；中间显示菜单',
                          ),
                          value: s.einkPaginated,
                          onChanged: (v) =>
                              ctrl.updateSettings(s.copyWith(einkPaginated: v)),
                        ),
                        SwitchListTile(
                          contentPadding: EdgeInsets.zero,
                          title: const Text('Android 硬件音量键翻页'),
                          subtitle: const Text('音量+ 上一页，音量- 下一页（墨水屏阅读时生效）'),
                          value: s.volumeKeysEnabled,
                          onChanged: (v) async {
                            await ctrl.updateSettings(
                              s.copyWith(volumeKeysEnabled: v),
                            );
                            _syncVolumeKeyChannel();
                          },
                        ),
                        const SizedBox(height: 6),
                        Text(
                          '防残影整屏黑白全刷（约 80ms）',
                          style: TextStyle(
                            fontSize: 13,
                            fontWeight: FontWeight.w600,
                            color: palette.ink,
                          ),
                        ),
                        const SizedBox(height: 8),
                        Wrap(
                          spacing: 8,
                          children: const <int>[0, 3, 5, 10].map((interval) {
                            final selected = s.einkFullRefreshEvery == interval;
                            final label = interval == 0
                                ? '关闭'
                                : '每 $interval 页';
                            return ChoiceChip(
                              label: Text(label),
                              selected: selected,
                              onSelected: (_) => ctrl.updateSettings(
                                s.copyWith(einkFullRefreshEvery: interval),
                              ),
                            );
                          }).toList(),
                        ),
                      ],
                      SwitchListTile(
                        key: const Key('reader_dark_switch'),
                        title: const Text('深色主题'),
                        value: s.darkThemeEnabled,
                        onChanged: (value) => ctrl.updateSettings(
                          s.copyWith(darkThemeEnabled: value),
                        ),
                      ),
                      SwitchListTile(
                        key: const Key('reader_ai_switch'),
                        title: const Text('AI 伴读'),
                        subtitle: const Text('自备 API；发送所选段落、文件及检索相关内容。'),
                        value: ctrl.aiConfig.enabled,
                        onChanged: ctrl.setAiEnabled,
                      ),
                      const SizedBox(height: 6),
                      Text(
                        '提示：长按任意段落可复制双语整段；单语阅读时双击段落可快速查看对照。',
                        style: TextStyle(
                          fontSize: 11.5,
                          color: palette.inkSecondary,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            );
          },
        );
      },
    );
    _settingsOpen = false;
    if (mounted) _syncVolumeKeyChannel();
  }
}

class _InlineFlipTag extends StatelessWidget {
  const _InlineFlipTag({
    required this.label,
    required this.eink,
    required this.onTap,
  });

  final String label;
  final bool eink;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final palette = OpenBookPalette.resolve(context, einkMode: eink);
    return GestureDetector(
      onTap: onTap,
      child: Container(
        margin: const EdgeInsets.only(left: 8, top: 4),
        padding: const EdgeInsets.symmetric(horizontal: 5, vertical: 2),
        decoration: BoxDecoration(
          border: Border.all(color: palette.border, width: 0.9),
          borderRadius: eink ? BorderRadius.zero : BorderRadius.circular(4),
        ),
        child: Text(
          label,
          style: TextStyle(
            fontSize: 10,
            fontWeight: FontWeight.w700,
            color: palette.inkSecondary,
          ),
        ),
      ),
    );
  }
}

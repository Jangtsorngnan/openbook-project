import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../models/book_models.dart';
import '../models/reader_models.dart';
import '../services/volume_key_service.dart';
import '../state/app_controller.dart';
import '../theme/app_theme.dart';
import '../widgets/eink_paginator.dart';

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

class _ReaderScreenState extends State<ReaderScreen> {
  final GlobalKey<ScaffoldState> _scaffoldKey = GlobalKey<ScaffoldState>();
  final FocusNode _focusNode = FocusNode();
  final ScrollController _scrollController = ScrollController();

  late String _chapterId;
  late String _edition;
  late ChapterData _chapter;
  late List<ChapterSummary> _toc;
  late bool _showToolbar;

  final Set<String> _flippedBlockIds = <String>{};
  String? _highlightedBlockId;
  int _pageIndex = 0;
  int _totalPages = 1;
  int _turnsSinceRefresh = 0;
  bool _flashingBlack = false;
  bool _jumpToLastPageOnLoad = false;

  StreamSubscription<VolumeKeyDirection>? _volumeSub;

  @override
  void initState() {
    super.initState();
    _showToolbar = widget.initialShowToolbar;
    final saved = widget.controller.progressFor(widget.book.id);

    _chapterId = _resolveInitialChapter(saved);
    _edition = _resolveInitialEdition(saved);
    _highlightedBlockId = widget.initialBlockId;
    _pageIndex = (widget.initialBlockId == null &&
            saved != null &&
            saved.chapterId == _chapterId)
        ? saved.pageIndex
        : 0;

    _loadTocAndChapter(saveProgress: false);
    _syncVolumeKeyChannel();
    _volumeSub = VolumeKeyService.instance.events.listen((direction) {
      if (!mounted || !widget.controller.settings.volumeKeysEnabled) return;
      if (direction == VolumeKeyDirection.up) {
        _handlePreviousPage();
      } else {
        _handleNextPage();
      }
    });
  }

  @override
  void dispose() {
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

  void _syncVolumeKeyChannel() {
    VolumeKeyService.instance.setEnabled(
      widget.controller.settings.volumeKeysEnabled,
    );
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
    setState(() {
      _chapterId = chapterId;
      _highlightedBlockId = null;
      _pageIndex = 0;
      _jumpToLastPageOnLoad = goLastPage;
      _chapter = widget.controller.parser.loadChapter(
        widget.book,
        _chapterId,
        edition: _edition,
      );
      _flippedBlockIds.clear();
    });
    if (_scrollController.hasClients) {
      _scrollController.jumpTo(0);
    }
    _persistProgress();
  }

  void _selectEdition(String edition) {
    if (_edition == edition) return;
    setState(() {
      _edition = edition;
      _loadTocAndChapter(saveProgress: true);
    });
  }

  void _persistProgress() {
    widget.controller.saveReadingProgress(
      ReadingProgress(
        bookId: widget.book.id,
        chapterId: _chapterId,
        edition: _edition,
        pageIndex: _pageIndex,
        scrollOffset:
            _scrollController.hasClients ? _scrollController.offset : 0.0,
        blockId: _highlightedBlockId,
        updatedAt: DateTime.now(),
      ),
    );
  }

  bool get _usePaginatedMode {
    final s = widget.controller.settings;
    return s.einkMode && s.einkPaginated;
  }

  int get _currentChapterIndex => widget.book.chapterIds.indexOf(_chapterId);

  void _handleNextPage() {
    if (!_usePaginatedMode) {
      if (_scrollController.hasClients) {
        final next = (_scrollController.offset + 360)
            .clamp(0.0, _scrollController.position.maxScrollExtent);
        _scrollController.jumpTo(next);
      }
      return;
    }

    if (_pageIndex + 1 < _totalPages) {
      setState(() {
        _pageIndex++;
        _highlightedBlockId = null;
      });
      _onEinkPageTurned();
      _persistProgress();
    } else if (_currentChapterIndex + 1 < widget.book.chapterIds.length) {
      _selectChapter(widget.book.chapterIds[_currentChapterIndex + 1]);
      _onEinkPageTurned();
    } else {
      _showBriefMessage('已是本书最后一页');
    }
  }

  void _handlePreviousPage() {
    if (!_usePaginatedMode) {
      if (_scrollController.hasClients) {
        final prev = (_scrollController.offset - 360)
            .clamp(0.0, _scrollController.position.maxScrollExtent);
        _scrollController.jumpTo(prev);
      }
      return;
    }

    if (_pageIndex > 0) {
      setState(() {
        _pageIndex--;
        _highlightedBlockId = null;
      });
      _onEinkPageTurned();
      _persistProgress();
    } else if (_currentChapterIndex > 0) {
      _selectChapter(
        widget.book.chapterIds[_currentChapterIndex - 1],
        goLastPage: true,
      );
      _onEinkPageTurned();
    } else {
      _showBriefMessage('已是本书第一页');
    }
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

  KeyEventResult _handleKeyEvent(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    final key = event.logicalKey;
    final volumeEnabled = widget.controller.settings.volumeKeysEnabled;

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
        final palette = OpenBookPalette.of(eink);

        return Focus(
          focusNode: _focusNode,
          autofocus: true,
          onKeyEvent: _handleKeyEvent,
          child: Stack(
            children: <Widget>[
              Scaffold(
                key: _scaffoldKey,
                drawer: _buildTocDrawer(palette, eink),
                backgroundColor: palette.background,
                appBar: _showToolbar
                    ? AppBar(
                        titleSpacing: 0,
                        leading: IconButton(
                          icon: const Icon(Icons.arrow_back),
                          onPressed: () => Navigator.of(context).pop(),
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
                          IconButton(
                            key: const Key('reader_toc_button'),
                            tooltip: '章节目录',
                            icon: const Icon(Icons.format_list_bulleted),
                            onPressed: () =>
                                _scaffoldKey.currentState?.openDrawer(),
                          ),
                          IconButton(
                            key: const Key('reader_eink_button'),
                            tooltip: eink ? '退出墨水屏模式' : '开启软件墨水屏模式',
                            icon: Icon(
                              eink ? Icons.contrast : Icons.chrome_reader_mode_outlined,
                            ),
                            onPressed: () => ctrl.toggleEinkMode(),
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
                  child: IgnorePointer(
                    child: ColoredBox(color: Colors.black),
                  ),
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
        const horizontalPad = 20.0;
        const topPad = 14.0;
        const footerHeight = 36.0;
        final contentWidth =
            (constraints.maxWidth - horizontalPad * 2).clamp(160.0, 1200.0);
        final contentHeight =
            (constraints.maxHeight - footerHeight - topPad - 12)
                .clamp(160.0, 3000.0);

        final pages = EinkPaginator.paginate(
          blocks: _chapter.blocks,
          maxWidth: contentWidth,
          maxHeight: contentHeight,
          fontSize: settings.fontSize,
          lineHeight: settings.lineHeight,
          readingMode: settings.readingMode,
          sideBySide: sideBySide,
          fontFamily: Theme.of(context).textTheme.bodyLarge?.fontFamily,
        );

        _totalPages = pages.length;
        if (_jumpToLastPageOnLoad) {
          _pageIndex = pages.length - 1;
          _jumpToLastPageOnLoad = false;
        } else if (_highlightedBlockId != null) {
          final target =
              EinkPaginator.findPageForBlock(pages, _highlightedBlockId);
          _pageIndex = target;
        }
        final safePageIndex = _pageIndex.clamp(0, pages.length - 1);
        _pageIndex = safePageIndex;
        final currentSlice = pages[safePageIndex];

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
                  padding: const EdgeInsets.fromLTRB(
                    horizontalPad,
                    topPad,
                    horizontalPad,
                    8,
                  ),
                  child: SingleChildScrollView(
                    physics: const NeverScrollableScrollPhysics(),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: currentSlice.blocks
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
              Container(
                height: footerHeight,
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
                        '第 ${safePageIndex + 1} / ${pages.length} 页 · ${_chapter.title}',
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
        return GestureDetector(
          behavior: HitTestBehavior.translucent,
          onTap: () => setState(() => _showToolbar = !_showToolbar),
          child: ListView(
            controller: _scrollController,
            physics: eink
                ? const ClampingScrollPhysics()
                : const BouncingScrollPhysics(),
            padding: const EdgeInsets.fromLTRB(20, 18, 20, 32),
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
                                widget.book.chapterIds[_currentChapterIndex - 1],
                              )
                          : null,
                      icon: const Icon(Icons.chevron_left, size: 18),
                      label: const Text('上一章'),
                    ),
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: OutlinedButton.icon(
                      onPressed: _currentChapterIndex + 1 <
                              widget.book.chapterIds.length
                          ? () => _selectChapter(
                                widget.book.chapterIds[_currentChapterIndex + 1],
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
          color: eink ? Colors.white : palette.highlightBg.withValues(alpha: 0.35),
          border: Border.all(
            color: eink ? Colors.black : palette.accent,
            width: eink ? 2 : 1.5,
          ),
        ),
        child: content,
      );
    }

    return Padding(
      padding: EdgeInsets.only(
        bottom: block.kind == BlockKind.heading ? 18 : 14,
      ),
      child: GestureDetector(
        onLongPress: () => _copyBilingualBlock(block),
        onDoubleTap: block.hasTranslation &&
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
    final file =
        widget.controller.parser.resolveAssetFile(widget.book.dirPath, block.asset);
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
                      0.2126, 0.7152, 0.0722, 0, 0,
                      0.2126, 0.7152, 0.0722, 0, 0,
                      0.2126, 0.7152, 0.0722, 0, 0,
                      0, 0, 0, 1, 0,
                    ])
                  : const ColorFilter.mode(Colors.transparent, BlendMode.dst),
              child: Image.file(
                file,
                height: 180,
                fit: BoxFit.contain,
              ),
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
          Container(
            height: eink ? 1.5 : 1,
            color: palette.border,
          ),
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
                Expanded(
                  child: Text(block.sourceText, style: secondaryStyle),
                ),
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
        onTap: () => ctrl.updateSettings(settings.copyWith(readingMode: target)),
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
                    borderRadius:
                        eink ? BorderRadius.zero : BorderRadius.circular(6),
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
            if (eink) ...<Widget>[
              GestureDetector(
                key: const Key('toggle_paginated_button'),
                onTap: () => ctrl.updateSettings(
                  settings.copyWith(einkPaginated: !settings.einkPaginated),
                ),
                child: Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 7,
                    vertical: 6,
                  ),
                  decoration: BoxDecoration(
                    color: settings.einkPaginated ? Colors.black : Colors.white,
                    border: Border.all(color: Colors.black, width: 1),
                  ),
                  child: Text(
                    settings.einkPaginated ? '分页翻页' : '连续滚动',
                    style: TextStyle(
                      fontSize: 12,
                      fontWeight: FontWeight.w700,
                      color:
                          settings.einkPaginated ? Colors.white : Colors.black,
                    ),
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
                  borderRadius:
                      eink ? BorderRadius.zero : BorderRadius.circular(6),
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
                  borderRadius:
                      eink ? BorderRadius.zero : BorderRadius.circular(6),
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
                separatorBuilder: (_, _) =>
                    Container(height: 1, color: palette.border.withValues(alpha: eink ? 1 : 0.5)),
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
                        fontWeight:
                            selected ? FontWeight.w700 : FontWeight.w400,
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

  void _showSettingsSheet(BuildContext context) {
    showModalBottomSheet<void>(
      context: context,
      backgroundColor:
          OpenBookPalette.of(widget.controller.settings.einkMode).surface,
      shape: RoundedRectangleBorder(
        borderRadius: widget.controller.settings.einkMode
            ? BorderRadius.zero
            : const BorderRadius.vertical(top: Radius.circular(16)),
        side: BorderSide(
          color: OpenBookPalette.of(widget.controller.settings.einkMode).border,
        ),
      ),
      builder: (_) {
        return ListenableBuilder(
          listenable: widget.controller,
          builder: (context, _) {
            final ctrl = widget.controller;
            final s = ctrl.settings;
            final eink = s.einkMode;
            final palette = OpenBookPalette.of(eink);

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
                              style: TextStyle(fontSize: 13, color: palette.ink),
                            ),
                          ),
                          Expanded(
                            child: Slider(
                              value: s.fontSize,
                              min: 14,
                              max: 28,
                              divisions: 14,
                              onChanged: (v) => ctrl.updateSettings(
                                s.copyWith(fontSize: v),
                              ),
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
                              style: TextStyle(fontSize: 13, color: palette.ink),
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
                      SwitchListTile(
                        contentPadding: EdgeInsets.zero,
                        title: const Text('墨水屏点击分页阅读'),
                        subtitle: const Text('左 30% 上一页 · 中 40% 菜单 · 右 30% 下一页'),
                        value: s.einkPaginated,
                        onChanged: (v) => ctrl.updateSettings(
                          s.copyWith(einkPaginated: v),
                        ),
                      ),
                      SwitchListTile(
                        contentPadding: EdgeInsets.zero,
                        title: const Text('Android 硬件音量键翻页'),
                        subtitle: const Text('音量+ 上一页，音量- 下一页（阅读时生效）'),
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
                          final label =
                              interval == 0 ? '关闭' : '每 $interval 页';
                          return ChoiceChip(
                            label: Text(label),
                            selected: selected,
                            onSelected: (_) => ctrl.updateSettings(
                              s.copyWith(einkFullRefreshEvery: interval),
                            ),
                          );
                        }).toList(),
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
    final palette = OpenBookPalette.of(eink);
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

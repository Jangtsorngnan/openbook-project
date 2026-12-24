import 'dart:async';
import 'dart:io';

import 'package:share_plus/share_plus.dart';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../data/text_drafts.dart';
import '../models/ai_config.dart';
import '../models/book_models.dart';
import '../models/book_bibliography.dart';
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
  final GlobalKey _embeddedAiKey = GlobalKey();
  final GlobalKey _readerBodyKey = GlobalKey();
  final ScrollController _scrollController = ScrollController(
    keepScrollOffset: false,
  );

  late String _chapterId;
  late String _edition;
  late ChapterData _chapter;
  late ChapterData _baseChapter;
  List<TextDraft> _textDrafts = [];
  bool _draftUnlocked = false;
  String? _draftLoadError;
  int _draftConflictCount = 0;
  TextDraftStore get _draftStore =>
      TextDraftStore(widget.controller.storage.stateDir, widget.book, _edition);

  late List<ChapterSummary> _toc;
  late bool _showToolbar;

  final Set<String> _flippedBlockIds = <String>{};
  String? _highlightedBlockId;
  int _pageIndex = 0;
  int _totalPages = 1;
  double? _pendingOffset;
  ({String id, double fraction})? _pendingAnchor;
  String? _pendingRevealBlockId;
  bool _syncQueued = false;
  bool? _wasPaginated;
  int? _legacyPage;
  bool _settingsOpen = false;
  bool _toolsOpen = false;
  bool _toolsEverOpened = false;
  bool _aiOpen = false;
  bool _referenceExpanded = true;
  bool _referenceOriginal = true;
  TextBlock? _referenceBlock;
  TextBlock? _aiSelectedBlock;
  String _aiSelectedText = '';
  bool _aiSelectedOriginal = false;
  String? _pressedTextBlockId;
  bool _pressedTextOriginal = false;
  double _split = .42;
  double _mobileAiFraction = .48;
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
    _toolsOpen = widget.controller.settings.referenceEnabled;
    _toolsEverOpened = _toolsOpen;
    _referenceExpanded = _toolsOpen;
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
      !_toolsVisible &&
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

  @override
  void didChangeMetrics() {
    // Capture the last laid-out paragraph before orientation/keyboard changes.
    if (mounted && _toolsOpen && _scrollController.hasClients) {
      _rememberReaderAnchor();
    }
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
        _pendingAnchor = null;
        _pendingOffset = null;
      } else if (_pendingAnchor != null) {
        final anchor = _pendingAnchor!;
        _pendingAnchor = null;
        final block = _renderedReaderBlocks()[anchor.id];
        final box = _readerBox;
        if (block != null && box != null) {
          final delta =
              block.localToGlobal(Offset.zero).dy -
              box.localToGlobal(Offset.zero).dy +
              block.size.height * anchor.fraction;
          pos.jumpTo(
            (pos.pixels + delta).clamp(0.0, pos.maxScrollExtent).toDouble(),
          );
        }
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
      // Opening the phone split can hide a just-selected lower paragraph.
      // Reveal only when it would otherwise fall behind the new chat pane.
      final revealId = _pendingRevealBlockId;
      if (revealId != null) {
        _pendingRevealBlockId = null;
        final block = _renderedReaderBlocks()[revealId];
        final box = _readerBox;
        if (block != null && box != null) {
          final top = box.localToGlobal(Offset.zero).dy;
          final start = block.localToGlobal(Offset.zero).dy - top;
          final end = start + block.size.height;
          if (start >= pos.viewportDimension - 12 || end <= 8) {
            pos.jumpTo(
              (pos.pixels + start - 12)
                  .clamp(0.0, pos.maxScrollExtent)
                  .toDouble(),
            );
          }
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
    _loadChapterWithDrafts();
    _flippedBlockIds.clear();
    if (saveProgress) {
      _persistProgress();
    }
  }

  void _loadChapterWithDrafts() {
    _baseChapter = widget.controller.parser.loadChapter(
      widget.book,
      _chapterId,
      edition: _edition,
    );
    _chapter = _baseChapter;
    _draftLoadError = null;
    _draftConflictCount = 0;
    try {
      final store = _draftStore;
      _textDrafts = store.list();
      final inspection = store.inspectChapter(_baseChapter, _textDrafts);
      _draftConflictCount = inspection.conflicts;
      _chapter = inspection.chapter;
    } catch (_) {
      _textDrafts = [];
      _draftLoadError = '个人改稿不可读取，保留原译';
    }
  }

  TextDraft? _draftFor(String id) => _textDrafts
      .where((draft) => draft.chapter == _chapterId && draft.id == id)
      .firstOrNull;

  bool _canEditDraft(TextBlock block, bool original) =>
      _draftUnlocked &&
      !original &&
      _draftLoadError == null &&
      block.kind != BlockKind.figure &&
      block.kind != BlockKind.gap;

  Future<void> _editTextDraft(TextBlock block) async {
    if (!_draftUnlocked || _draftLoadError != null) return;
    final chapterId = _chapterId, edition = _edition, store = _draftStore;
    final base = _baseChapter.blocks
        .where((item) => item.id == block.id)
        .firstOrNull;
    if (base == null) return;
    final existing = _draftFor(block.id);
    bool conflicting;
    try {
      conflicting = existing != null && store.conflict(existing, base);
      if (existing == null && !store.eligible(chapterId, base)) {
        _showBriefMessage('本段没有本版独立译文，请切换底本版次校订');
        return;
      }
    } catch (_) {
      _showBriefMessage('无法读取本版底本，未改动书稿');
      return;
    }
    // TextFormField owns its controller until the dialog's exit animation
    // completes. Capture the submitted text before the route is dismissed.
    final initialText = existing?.text ?? base.translatedText ?? '';
    var draftText = initialText;
    _settingsOpen = true;
    _syncVolumeKeyChannel();
    final result = await showDialog<({String action, String text})>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(conflicting ? '个人改稿冲突' : '校订译文'),
        content: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              if (conflicting) const Text('底本已变化，旧草稿未覆盖现译。可恢复当前底本，或取消保留草稿。'),
              if (conflicting)
                SelectableText('当前底本：${base.translatedText ?? ""}'),
              TextFormField(
                key: const Key('draft_text_input'),
                initialValue: initialText,
                onChanged: (value) => draftText = value,
                readOnly: conflicting,
                minLines: 3,
                maxLines: 8,
                decoration: const InputDecoration(labelText: '个人译文'),
              ),
            ],
          ),
        ),
        actions: [
          if (existing != null)
            TextButton(
              key: const Key('restore_text_draft'),
              onPressed: () => Navigator.pop(ctx, (action: 'restore', text: '')),
              child: const Text('恢复原译'),
            ),
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: const Text('取消'),
          ),
          if (!conflicting)
            TextButton(
              key: const Key('save_text_draft'),
              onPressed: () => Navigator.pop(
                ctx,
                (action: 'save', text: draftText),
              ),
              child: const Text('保存'),
            ),
        ],
      ),
    );
    _settingsOpen = false;
    if (!mounted) return;
    _syncVolumeKeyChannel();
    if (result == null || _edition != edition || _chapterId != chapterId) {
      return;
    }
    try {
      if (result.action == 'restore') {
        store.restore(chapterId, block.id, expected: existing);
      } else {
        store.save(chapterId, base, result.text, existing: existing);
      }
      _rememberReaderAnchor();
      setState(() {
        _referenceBlock = null;
        _clearAiSelection();
        _loadChapterWithDrafts();
      });
      _scheduleScrollSync();
      _showBriefMessage(result.action == 'restore' ? '已恢复底本译文' : '已保存个人改稿');
    } catch (error) {
      _showBriefMessage(error.toString());
    }
  }

  Future<void> _manageTextDrafts() async {
    final store = _draftStore;
    final selected = await showDialog<TextDraft>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('个人改稿'),
        content: SizedBox(
          width: 360,
          height: MediaQuery.sizeOf(ctx).height * .35,
          child: ListView(
            shrinkWrap: true,
            children: _textDrafts
                .map(
                  (draft) => ListTile(
                    title: Text('${draft.chapter} · ${draft.id}'),
                    subtitle: Text(
                      draft.text,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                    ),
                    trailing: TextButton(
                      onPressed: () => Navigator.pop(ctx, draft),
                      child: const Text('恢复原译'),
                    ),
                  ),
                )
                .toList(),
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: const Text('关闭'),
          ),
        ],
      ),
    );
    if (!mounted || selected == null) return;
    // Removing a personal sidecar may discard user work; confirm explicitly.
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('恢复底本译文？'),
        content: const Text('仅移除此段个人改稿，不修改书库。'),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: const Text('取消'),
          ),
          TextButton(
            onPressed: () => Navigator.pop(ctx, true),
            child: const Text('恢复'),
          ),
        ],
      ),
    );
    if (!mounted || confirmed != true || store.edition != _edition) return;
    try {
      store.restore(selected.chapter, selected.id, expected: selected);
      _rememberReaderAnchor();
      setState(() {
        _referenceBlock = null;
        _clearAiSelection();
        _loadChapterWithDrafts();
      });
      _scheduleScrollSync();
      _showBriefMessage('已移除个人改稿');
    } catch (error) {
      _showBriefMessage(error.toString());
    }
  }

  Future<void> _exportTextDrafts() async {
    if (_draftLoadError != null || _textDrafts.isEmpty) {
      _showBriefMessage(_draftLoadError ?? '暂无个人改稿');
      return;
    }
    final store = _draftStore, edition = _edition;
    var stationId = '';
    final target = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('导出个人改稿'),
        content: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text('请核对目标站内书号及译本 $edition。设备书号不是站内投稿书号，未核对不要导出。'),
              TextFormField(
                key: const Key('draft_station_id'),
                onChanged: (value) => stationId = value,
                decoration: const InputDecoration(labelText: '目标站内书号'),
                autocorrect: false,
                enableSuggestions: false,
              ),
            ],
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: const Text('取消'),
          ),
          TextButton(
            key: const Key('confirm_draft_export'),
            onPressed: () => Navigator.pop(ctx, stationId.trim()),
            child: const Text('已核对，导出'),
          ),
        ],
      ),
    );
    if (!mounted || target == null || _edition != edition) return;
    try {
      final data = store.exportBundle(stationId: target, confirmed: true);
      final dir = await Directory.systemTemp.createTemp('openbook-draft-');
      final file = await File('${dir.path}/revisions.json')
          .writeAsString(data, flush: true);
      if (!mounted) return;
      final size = MediaQuery.sizeOf(context);
      await SharePlus.instance.share(
        ShareParams(
          files: [XFile(file.path)],
          subject: 'OpenBook 个人文字改稿',
          sharePositionOrigin: Rect.fromLTWH(
            size.width / 2,
            size.height / 2,
            1,
            1,
          ),
        ),
      );
    } catch (error) {
      if (mounted) _showBriefMessage(error.toString());
    }
  }

  void _selectChapter(String chapterId, {bool goLastPage = false}) {
    if (!widget.book.chapterIds.contains(chapterId)) return;
    _saveTimer?.cancel();
    setState(() {
      _referenceBlock = null;
      _clearAiSelection();
      _pendingAnchor = null;
      _pendingRevealBlockId = null;
      _chapterId = chapterId;
      _highlightedBlockId = null;
      _pageIndex = 0;
      _pendingOffset = goLastPage ? double.infinity : 0.0;
      _totalPages = 1;
      _jumpKey = null;
      _legacyPage = null;
      _loadChapterWithDrafts();
      _flippedBlockIds.clear();
    });
    _scheduleScrollSync();
  }

  void _selectEdition(String edition) {
    if (_edition == edition) return;
    _rememberReaderAnchor();
    setState(() {
      _referenceBlock = null;
      _clearAiSelection();
      _edition = edition;
      _draftUnlocked = false;
      _pendingRevealBlockId = null;
      _loadTocAndChapter(saveProgress: false);
      if (_pendingAnchor == null) {
        _pendingOffset = _scrollController.hasClients
            ? _scrollController.offset
            : 0.0;
      }
    });
    _scheduleScrollSync();
  }

  void _persistProgress() {
    if (_pendingOffset != null ||
        _pendingAnchor != null ||
        !_scrollController.hasClients) {
      return;
    }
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

  bool get _wideReader => MediaQuery.sizeOf(context).width >= 900;

  bool get _toolsVisible =>
      _toolsOpen &&
      (_wideReader || (_aiOpen && widget.controller.aiConfig.enabled));

  // Existing block subtree markers make it possible to retain the visible
  // paragraph through language/font reflow, without a GlobalKey per paragraph
  // or any work on every scroll event.
  Map<String, RenderBox> _renderedReaderBlocks() {
    final result = <String, RenderBox>{};
    void visit(Element element) {
      final key = element.widget.key;
      if (key is ValueKey<String> && key.value.startsWith('reader_block_')) {
        final render = element.findRenderObject();
        if (render is RenderBox && render.attached && render.hasSize) {
          result[key.value.substring('reader_block_'.length)] = render;
        }
      } else {
        element.visitChildElements(visit);
      }
    }

    _readerBodyKey.currentContext?.visitChildElements(visit);
    return result;
  }

  RenderBox? get _readerBox {
    final render = _readerBodyKey.currentContext?.findRenderObject();
    return render is RenderBox && render.attached && render.hasSize
        ? render
        : null;
  }

  ({String id, double fraction})? _visibleReaderAnchor() {
    final box = _readerBox;
    if (box == null) return null;
    final top = box.localToGlobal(Offset.zero).dy;
    final blocks = _renderedReaderBlocks();
    String? id;
    double nearest = double.infinity;
    double fraction = 0;
    for (final entry in blocks.entries) {
      final render = entry.value;
      final start = render.localToGlobal(Offset.zero).dy;
      final end = start + render.size.height;
      final distance = start <= top && end >= top
          ? 0.0
          : start > top
          ? start - top
          : top - end;
      if (distance < nearest) {
        id = entry.key;
        nearest = distance;
        fraction = render.size.height <= 0
            ? 0
            : ((top - start) / render.size.height).clamp(0.0, 1.0).toDouble();
      }
    }
    return id == null ? null : (id: id, fraction: fraction);
  }

  TextBlock? _visibleReferenceBlock() {
    final id = _visibleReaderAnchor()?.id;
    return _chapter.blocks
        .where(
          (b) =>
              b.id == id &&
              b.kind != BlockKind.figure &&
              b.kind != BlockKind.gap,
        )
        .firstOrNull;
  }

  void _rememberReaderAnchor() {
    if (_pendingOffset != null ||
        _pendingAnchor != null ||
        !_scrollController.hasClients) {
      return;
    }
    _pendingAnchor = _visibleReaderAnchor();
    _scheduleScrollSync();
  }

  void _updateReadingLayout(AppSettings next) {
    _rememberReaderAnchor();
    unawaited(widget.controller.updateSettings(next));
  }

  void _rememberReaderOffset() {
    if (_scrollController.hasClients &&
        _pendingOffset == null &&
        _pendingAnchor == null) {
      _pendingOffset = _scrollController.offset;
      _scheduleScrollSync();
    }
  }

  void _clearAiSelection() {
    _aiSelectedBlock = null;
    _aiSelectedText = '';
    _aiSelectedOriginal = false;
    _pressedTextBlockId = null;
  }

  bool _displayingOriginal(TextBlock block) {
    final mode = widget.controller.settings.readingMode;
    final flipped = _flippedBlockIds.contains(block.id);
    return !block.hasTranslation ||
        (mode == ReadingMode.original
            ? !flipped
            : mode == ReadingMode.translation && flipped);
  }

  bool get _canSelectAiText =>
      widget.controller.aiConfig.enabled &&
      _toolsVisible &&
      _aiOpen &&
      !_usePaginatedMode;

  void _trackAiSelection(
    TextBlock block, {
    required bool original,
    String text = '',
  }) {
    if (!_canSelectAiText || !_chapter.blocks.contains(block)) return;
    if (_aiSelectedBlock == block &&
        _aiSelectedText == text &&
        _aiSelectedOriginal == original) {
      return;
    }
    setState(() {
      _aiSelectedBlock = block;
      _aiSelectedText = text;
      _aiSelectedOriginal = original;
      _referenceBlock = block;
    });
  }

  void _openTools({
    bool ai = false,
    TextBlock? selectedBlock,
    String? selectedText,
    bool? selectedOriginal,
  }) {
    if (ai && !widget.controller.aiConfig.enabled) return;
    if (!_wideReader && !ai) {
      unawaited(_showReferenceSheet(selectedBlock));
      return;
    }
    final visible = _visibleReferenceBlock();
    final wasAiVisible = _toolsVisible && _aiOpen;
    _rememberReaderOffset();
    setState(() {
      _toolsOpen = true;
      _toolsEverOpened = true;
      if (!ai || widget.controller.settings.referenceEnabled) {
        _referenceExpanded = true;
      }
      if (ai && !wasAiVisible && selectedBlock == null) _clearAiSelection();
      _aiOpen = ai || _aiOpen;
      if (selectedBlock != null && selectedBlock.kind != BlockKind.figure) {
        _referenceBlock = selectedBlock;
      } else if (visible != null) {
        _referenceBlock = visible;
      }
      if (ai && selectedBlock != null) {
        _aiSelectedBlock = selectedBlock;
        _aiSelectedText = selectedText ?? '';
        _aiSelectedOriginal =
            selectedOriginal ?? _displayingOriginal(selectedBlock);
        if (!_wideReader) _pendingRevealBlockId = selectedBlock.id;
      }
    });
    if (_pendingRevealBlockId != null) _scheduleScrollSync();
    _syncVolumeKeyChannel();
  }

  void _closeTools() {
    // The reader is never unmounted. A larger viewport may clamp the final
    // offset at the chapter end, but the same reading position stays visible.
    FocusScope.of(context).unfocus();
    _rememberReaderOffset();
    setState(() {
      _toolsOpen = false;
      _clearAiSelection();
    });
    _syncVolumeKeyChannel();
  }

  TextBlock? get _referenceText {
    final reference = _referenceBlock;
    final matches =
        reference != null &&
        _chapter.blocks.any((block) => block.id == reference.id);
    final texts = _chapter.blocks.where(
      (block) => block.kind != BlockKind.gap && block.kind != BlockKind.figure,
    );
    return matches
        ? reference
        : texts.where((block) => block.kind != BlockKind.heading).firstOrNull ??
              texts.firstOrNull;
  }

  Widget _buildReferenceBody(AppSettings settings, OpenBookPalette palette) {
    final referenceText = _referenceText;
    return SingleChildScrollView(
      key: const Key('reader_reference_body'),
      padding: const EdgeInsets.fromLTRB(14, 8, 14, 12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (referenceText != null) ...[
            Text(
              referenceText.id,
              style: TextStyle(color: palette.inkSecondary, fontSize: 11),
            ),
            const SizedBox(height: 8),
            SelectableText(
              _referenceOriginal
                  ? referenceText.sourceText
                  : referenceText.displayTranslation,
              style: TextStyle(
                fontSize: settings.fontSize - 2,
                height: settings.lineHeight,
                color: palette.ink,
              ),
            ),
            TextButton.icon(
              onPressed: () => _copyBilingualBlock(referenceText),
              icon: const Icon(Icons.copy, size: 14),
              label: const Text('复制双语'),
            ),
          ],
          if (referenceText == null) const Text('暂无文字'),
        ],
      ),
    );
  }

  Future<void> _showReferenceSheet(TextBlock? selectedBlock) async {
    final visible =
        selectedBlock != null && selectedBlock.kind != BlockKind.figure
        ? selectedBlock
        : _visibleReferenceBlock();
    if (visible != null) setState(() => _referenceBlock = visible);
    _settingsOpen = true;
    _syncVolumeKeyChannel();
    final settings = widget.controller.settings;
    final palette = OpenBookPalette.resolve(
      context,
      einkMode: settings.einkMode,
    );
    await showModalBottomSheet<void>(
      context: context,
      backgroundColor: palette.surface,
      builder: (sheetContext) => StatefulBuilder(
        builder: (context, updateSheet) => SafeArea(
          child: Column(
            children: [
              Row(
                children: [
                  const SizedBox(width: 14),
                  const Expanded(
                    child: Text(
                      '参照区',
                      style: TextStyle(fontWeight: FontWeight.w600),
                    ),
                  ),
                  TextButton(
                    key: const Key('reader_reference_language'),
                    onPressed: () => updateSheet(
                      () => _referenceOriginal = !_referenceOriginal,
                    ),
                    child: Text(_referenceOriginal ? '原文' : '译文'),
                  ),
                  IconButton(
                    icon: const Icon(Icons.close),
                    tooltip: '关闭参照区',
                    onPressed: () => Navigator.of(sheetContext).pop(),
                  ),
                ],
              ),
              Divider(height: 1, color: palette.border),
              Expanded(child: _buildReferenceBody(settings, palette)),
            ],
          ),
        ),
      ),
    );
    _settingsOpen = false;
    if (mounted) _syncVolumeKeyChannel();
  }

  Widget _buildEmbeddedAi({required bool wide}) => KeyedSubtree(
    key: _embeddedAiKey,
    child: AiCompanionScreen(
      key: const Key('reader_embedded_ai'),
      controller: widget.controller,
      currentBook: widget.book,
      currentChapterId: _chapterId,
      initialSelectedBlock: _aiSelectedBlock,
      initialSelectedText: _aiSelectedText,
      initialSelectedOriginal: _aiSelectedOriginal,
      currentEdition: _edition,
      onClearContext: () => setState(() {
        _clearAiSelection();
      }),
      embedded: true,
      onCollapse: () {
        if (wide) {
          FocusScope.of(context).unfocus();
          setState(() {
            _aiOpen = false;
            _clearAiSelection();
          });
        } else {
          _closeTools();
        }
      },
      onCitationJump: (target) {
        if (wide || target.bookId != widget.book.id) {
          _closeTools();
        } else {
          FocusScope.of(context).unfocus();
        }
        _applyCitationJump(target);
      },
    ),
  );

  Widget _buildToolsPanel(
    AppSettings settings,
    OpenBookPalette palette, {
    required bool wide,
  }) {
    final aiEnabled = widget.controller.aiConfig.enabled;
    Widget sectionHeader(
      String title,
      bool open,
      VoidCallback toggle, {
      Widget? action,
      Key? key,
    }) => SizedBox(
      height: 42,
      child: Row(
        children: <Widget>[
          const SizedBox(width: 12),
          Expanded(
            child: Text(
              title,
              style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 13),
            ),
          ),
          ?action,
          IconButton(
            key: key,
            tooltip: open ? '折叠$title' : '展开$title',
            onPressed: toggle,
            icon: Icon(open ? Icons.expand_less : Icons.expand_more),
          ),
        ],
      ),
    );

    return Material(
      color: palette.surface,
      child: Column(
        children: [
          SizedBox(
            height: 42,
            child: Row(
              children: [
                const SizedBox(width: 12),
                const Expanded(
                  child: Text(
                    '阅读工具',
                    style: TextStyle(fontWeight: FontWeight.w700),
                  ),
                ),
                IconButton(
                  key: const Key('reader_tools_close'),
                  tooltip: '关闭阅读工具',
                  icon: const Icon(Icons.close),
                  onPressed: _closeTools,
                ),
              ],
            ),
          ),
          Divider(height: 1, color: palette.border),
          Expanded(
            child: LayoutBuilder(
              builder: (context, bounds) {
                final aiExpanded = aiEnabled && _aiOpen;
                // Keep sufficient chat space even when the keyboard is raised.
                final compact = bounds.maxHeight < 360;
                final showReferenceBody =
                    _referenceExpanded && !(compact && aiExpanded);
                final both = showReferenceBody && aiExpanded;
                final referenceHeight = both
                    ? ((bounds.maxHeight - 100) * _split)
                          .clamp(48.0, bounds.maxHeight - 180)
                          .toDouble()
                    : 0.0;
                Widget source = Column(
                  children: [
                    sectionHeader(
                      '参照区',
                      _referenceExpanded,
                      () => setState(
                        () => _referenceExpanded = !_referenceExpanded,
                      ),
                      key: const Key('reader_reference_fold'),
                      action: TextButton(
                        key: const Key('reader_reference_language'),
                        onPressed: () => setState(
                          () => _referenceOriginal = !_referenceOriginal,
                        ),
                        child: Text(_referenceOriginal ? '原文' : '译文'),
                      ),
                    ),
                    if (showReferenceBody)
                      Expanded(child: _buildReferenceBody(settings, palette)),
                  ],
                );
                Widget chat = Stack(
                  children: [
                    Positioned.fill(
                      child: Offstage(
                        offstage: !aiExpanded,
                        child: OverflowBox(
                          minHeight: aiExpanded ? null : 420,
                          maxHeight: aiExpanded ? null : 420,
                          child: _buildEmbeddedAi(wide: true),
                        ),
                      ),
                    ),
                    if (!aiExpanded)
                      sectionHeader(
                        'AI 伴读',
                        false,
                        () => setState(() => _aiOpen = true),
                        key: const Key('reader_ai_fold'),
                      ),
                  ],
                );
                final refSize = both
                    ? referenceHeight + 42
                    : showReferenceBody
                    ? bounds.maxHeight - (aiEnabled ? 43 : 0)
                    : 42.0;
                final sourcePane = SizedBox(
                  key: const Key('reader_reference_host'),
                  height: refSize.clamp(0.0, bounds.maxHeight).toDouble(),
                  child: source,
                );
                final aiPane = SizedBox(
                  key: const Key('reader_ai_host'),
                  height: aiExpanded
                      ? (bounds.maxHeight - refSize - (both ? 12 : 1))
                            .clamp(0.0, bounds.maxHeight)
                            .toDouble()
                      : 42.0,
                  child: chat,
                );
                final separator = both
                    ? GestureDetector(
                        key: const Key('reader_tools_split'),
                        behavior: HitTestBehavior.opaque,
                        onVerticalDragUpdate: (d) => setState(() {
                          final delta = d.delta.dy / bounds.maxHeight;
                          _split = (_split + (wide ? -delta : delta))
                              .clamp(.25, .65)
                              .toDouble();
                        }),
                        onDoubleTap: () => setState(() => _split = .42),
                        child: SizedBox(
                          height: 12,
                          child: Center(
                            child: Container(
                              width: 32,
                              height: 3,
                              color: palette.border,
                            ),
                          ),
                        ),
                      )
                    : const Divider(height: 1);
                return Column(
                  children: [
                    if (wide && aiEnabled) aiPane,
                    if (wide && aiEnabled) separator,
                    sourcePane,
                    if (!wide && aiEnabled) separator,
                    if (!wide && aiEnabled) aiPane,
                    if (!showReferenceBody && !aiExpanded) const Spacer(),
                  ],
                );
              },
            ),
          ),
        ],
      ),
    );
  }

  void _applyCitationJump(CitationJumpTarget target) {
    if (target.bookId == widget.book.id) {
      final nextChapter = widget.book.chapterIds.contains(target.chapterId)
          ? target.chapterId
          : _chapterId;
      _saveTimer?.cancel();
      setState(() {
        _chapterId = nextChapter;
        _referenceBlock = null;
        _clearAiSelection();
        _pendingAnchor = null;
        _pendingRevealBlockId = null;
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
    final original = _pressedTextBlockId == block.id
        ? _pressedTextOriginal
        : _displayingOriginal(block);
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
            if (widget.controller.aiConfig.enabled)
              ListTile(
                key: const Key('block_ask_ai_action'),
                leading: Icon(
                  Icons.auto_awesome_outlined,
                  color: palette.accent,
                ),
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
                  _openTools(
                    ai: true,
                    selectedBlock: block,
                    selectedOriginal: original,
                  );
                },
              ),
            if (_canEditDraft(block, original) ||
                (_draftUnlocked && _draftFor(block.id) != null))
              ListTile(
                key: const Key('block_edit_draft_action'),
                leading: const Icon(Icons.edit_outlined),
                title: Text(_draftFor(block.id) == null ? '校订译文' : '个人改稿'),
                onTap: () {
                  Navigator.of(ctx).pop();
                  _editTextDraft(block);
                },
              ),
            ListTile(
              key: const Key('block_reference_action'),
              leading: const Icon(Icons.subject_outlined),
              title: const Text('查看参照'),
              onTap: () {
                Navigator.of(ctx).pop();
                _openTools(selectedBlock: block);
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
    if (_toolsVisible || event is! KeyDownEvent) return KeyEventResult.ignored;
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
                              _draftLoadError ??
                                  (_draftConflictCount > 0
                                      ? '${_chapter.title} · 改稿冲突'
                                      : _chapter.title),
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
                          if (ctrl.aiConfig.enabled ||
                              settings.referenceEnabled ||
                              _toolsOpen)
                            IconButton(
                              key: const Key('reader_ai_button'),
                              tooltip: '阅读工具',
                              icon: const Icon(Icons.vertical_split_outlined),
                              onPressed: () => _toolsVisible
                                  ? _closeTools()
                                  : _openTools(ai: ctrl.aiConfig.enabled),
                            ),
                          IconButton(
                            key: const Key('reader_toc_button'),
                            tooltip: '章节目录',
                            icon: const Icon(Icons.format_list_bulleted),
                            onPressed: () =>
                                _scaffoldKey.currentState?.openDrawer(),
                          ),
                          if (_draftStore.usable)
                            IconButton(
                              key: const Key('reader_draft_lock'),
                              tooltip: _draftUnlocked ? '锁定校订' : '解锁校订',
                              icon: Icon(
                                _draftUnlocked
                                    ? Icons.lock_open
                                    : Icons.lock_outline,
                              ),
                              onPressed: () => setState(
                                () => _draftUnlocked = !_draftUnlocked,
                              ),
                            ),
                          IconButton(
                            key: const Key('reader_settings_button'),
                            tooltip: '阅读设置',
                            icon: const Icon(Icons.settings_outlined),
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
                  child: LayoutBuilder(
                    builder: (context, bounds) {
                      final wide = bounds.maxWidth >= 900;
                      final sideWidth = (bounds.maxWidth * .36)
                          .clamp(335.0, 500.0)
                          .toDouble();
                      final showNarrowAi =
                          !wide &&
                          _toolsOpen &&
                          _aiOpen &&
                          ctrl.aiConfig.enabled;
                      final available = bounds.maxHeight - 12;
                      // Reserve enough of the real reader above the chat.
                      // With a raised keyboard, the chat can use more space while
                      // the same reader ScrollController remains mounted.
                      final minAi = available < 300 ? available * .58 : 180.0;
                      final maxAi = available < 300
                          ? available * .82
                          : available - 110;
                      final chatHeight = available > 0
                          ? (available * _mobileAiFraction)
                                .clamp(minAi, maxAi)
                                .toDouble()
                          : 0.0;
                      return Stack(
                        children: [
                          KeyedSubtree(
                            key: _readerBodyKey,
                            child: Padding(
                              key: const Key('reader_main_body'),
                              padding: EdgeInsets.only(
                                right: _toolsOpen && wide ? sideWidth : 0,
                                bottom: showNarrowAi ? chatHeight + 12 : 0,
                              ),
                              child: Column(
                                children: [
                                  Expanded(
                                    child: _usePaginatedMode
                                        ? _buildPaginatedBody(
                                            settings,
                                            palette,
                                            eink,
                                          )
                                        : _buildScrollBody(
                                            settings,
                                            palette,
                                            eink,
                                          ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                          if (_toolsEverOpened &&
                              (wide || ctrl.aiConfig.enabled))
                            Positioned(
                              left: wide ? bounds.maxWidth - sideWidth : 0,
                              right: 0,
                              top: wide ? 0 : null,
                              height: wide
                                  ? null
                                  : (showNarrowAi ? chatHeight : 420),
                              bottom: 0,
                              child: Offstage(
                                offstage: wide ? !_toolsOpen : !showNarrowAi,
                                child: wide
                                    ? _buildToolsPanel(
                                        settings,
                                        palette,
                                        wide: true,
                                      )
                                    : _buildEmbeddedAi(wide: false),
                              ),
                            ),
                          if (showNarrowAi)
                            Positioned(
                              left: 0,
                              right: 0,
                              bottom: chatHeight,
                              height: 12,
                              child: GestureDetector(
                                key: const Key('reader_mobile_split'),
                                behavior: HitTestBehavior.opaque,
                                onVerticalDragUpdate: (d) {
                                  _rememberReaderOffset();
                                  setState(
                                    () => _mobileAiFraction =
                                        (_mobileAiFraction -
                                                d.delta.dy / available)
                                            .clamp(.25, .8)
                                            .toDouble(),
                                  );
                                },
                                onDoubleTap: () =>
                                    setState(() => _mobileAiFraction = .48),
                                child: ColoredBox(
                                  color: palette.surface,
                                  child: Center(
                                    child: Container(
                                      width: 32,
                                      height: 3,
                                      color: palette.border,
                                    ),
                                  ),
                                ),
                              ),
                            ),
                        ],
                      );
                    },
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
        onTap:
            _wideReader &&
                _toolsOpen &&
                !_usePaginatedMode &&
                block.kind != BlockKind.figure
            ? () => setState(() => _referenceBlock = block)
            : null,
        onLongPress: _canSelectAiText && block.kind != BlockKind.figure
            ? null
            : () =>
                  (_draftUnlocked ||
                      widget.controller.aiConfig.enabled ||
                      settings.referenceEnabled)
                  ? _showBlockActionSheet(block)
                  : _copyBilingualBlock(block),
        // Paginated e-ink must turn on the first tap; a nested double-tap
        // recognizer wins the gesture arena and delays/drops that turn.
        // The inline translation/original tag still switches individual blocks.
        onDoubleTap:
            !_usePaginatedMode &&
                !_canSelectAiText &&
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
        child: KeyedSubtree(
          key: Key('reader_block_${block.id}'),
          child: content,
        ),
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

  Widget _readerText(
    TextBlock block,
    String text,
    TextStyle style, {
    required bool original,
  }) {
    if (!_canSelectAiText) {
      final child = Text(text, style: style);
      if (!widget.controller.aiConfig.enabled && !_draftUnlocked) return child;
      // Record which half of a bilingual block receives the long press without
      // stealing e-ink paging, ordinary taps, or the existing block menu.
      return Listener(
        onPointerDown: (_) {
          _pressedTextBlockId = block.id;
          _pressedTextOriginal = original;
        },
        child: child,
      );
    }
    String selected(TextSelection selection) {
      if (selection.isCollapsed ||
          selection.start < 0 ||
          selection.end > text.length) {
        return '';
      }
      return selection.textInside(text);
    }

    return SelectableText(
      text,
      key: Key(
        'reader_select_${block.id}_${original ? "original" : "translation"}',
      ),
      style: style,
      onTap: () => _trackAiSelection(block, original: original),
      onSelectionChanged: (selection, cause) {
        // Don't erase the last selection when the chat field takes focus.
        final value = selected(selection);
        if (value.isNotEmpty) {
          _trackAiSelection(block, original: original, text: value);
        }
      },
      contextMenuBuilder: (context, editable) {
        final current = selected(editable.textEditingValue.selection);
        void close() {
          editable.hideToolbar();
        }

        return AdaptiveTextSelectionToolbar(
          anchors: editable.contextMenuAnchors,
          children: [
            TextButton(
              key: const Key('block_ask_ai_action'),
              onPressed: () {
                close();
                _openTools(
                  ai: true,
                  selectedBlock: block,
                  selectedText: current,
                  selectedOriginal: original,
                );
              },
              child: const Text('问 AI'),
            ),
            if (_canEditDraft(block, original))
              TextButton(
                key: const Key('block_edit_draft_action'),
                onPressed: () {
                  close();
                  _editTextDraft(block);
                },
                child: const Text('校订译文'),
              ),
            TextButton(
              key: const Key('block_reference_action'),
              onPressed: () {
                close();
                _openTools(selectedBlock: block);
              },
              child: const Text('参照'),
            ),
            TextButton(
              key: const Key('block_copy_action'),
              onPressed: () {
                close();
                _copyBilingualBlock(block);
              },
              child: const Text('复制双语'),
            ),
            ...AdaptiveTextSelectionToolbar.getAdaptiveButtons(
              context,
              editable.contextMenuButtonItems,
            ),
          ],
        );
      },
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
              Expanded(
                child: _readerText(
                  block,
                  text,
                  primaryStyle,
                  original: isFlipped || !block.hasTranslation,
                ),
              ),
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
              Expanded(
                child: _readerText(
                  block,
                  text,
                  primaryStyle,
                  original: !isFlipped || !block.hasTranslation,
                ),
              ),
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
            _readerText(
              block,
              block.displayTranslation,
              primaryStyle,
              original: !block.hasTranslation,
            ),
          );
        }
        if (sideBySide) {
          return wrapHeadingRule(
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Expanded(
                  child: _readerText(
                    block,
                    block.displayTranslation,
                    primaryStyle,
                    original: false,
                  ),
                ),
                const SizedBox(width: 20),
                Expanded(
                  child: _readerText(
                    block,
                    block.sourceText,
                    secondaryStyle,
                    original: true,
                  ),
                ),
              ],
            ),
          );
        }
        return wrapHeadingRule(
          Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              _readerText(
                block,
                block.displayTranslation,
                primaryStyle,
                original: false,
              ),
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
                child: _readerText(
                  block,
                  block.sourceText,
                  secondaryStyle,
                  original: true,
                ),
              ),
            ],
          ),
        );
    }
  }

  Widget _buildTocDrawer(OpenBookPalette palette, bool eink) {
    final bibliography = bookBibliography(widget.book.bibliography, _edition);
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
            if (bibliography.isNotEmpty)
              Align(
                alignment: Alignment.centerLeft,
                child: TextButton(
                  key: const Key('reader_book_bibliography'),
                  onPressed: () => showDialog<void>(
                    context: context,
                    builder: (context) => AlertDialog(
                      title: const Text('书籍信息'),
                      content: SizedBox(
                        width: 380,
                        child: SingleChildScrollView(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              for (final section in bibliography) ...[
                                Text(
                                  section.title,
                                  style: TextStyle(
                                    fontWeight: FontWeight.w600,
                                    color: palette.ink,
                                  ),
                                ),
                                for (final line in section.lines)
                                  Padding(
                                    padding: const EdgeInsets.only(top: 4),
                                    child: Text(line),
                                  ),
                                const SizedBox(height: 12),
                              ],
                            ],
                          ),
                        ),
                      ),
                      actions: [
                        TextButton(
                          onPressed: () => Navigator.of(context).pop(),
                          child: const Text('关闭'),
                        ),
                      ],
                    ),
                  ),
                  child: const Text('书籍信息'),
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
      isScrollControlled: true,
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
            final activeLanguage = widget.book.editionLanguages[_edition] ?? '';
            final languageEditions = widget.book.editionsForLanguage(
              activeLanguage,
            );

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
                            '阅读设置',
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
                      if (_textDrafts.isNotEmpty)
                        TextButton.icon(
                          key: const Key('manage_text_drafts'),
                          icon: const Icon(Icons.edit_note),
                          label: Text('个人改稿（${_textDrafts.length}）'),
                          onPressed: () {
                            Navigator.of(context).pop();
                            _manageTextDrafts();
                          },
                        ),
                      if (_textDrafts.isNotEmpty || _draftLoadError != null)
                        TextButton.icon(
                          key: const Key('export_text_drafts'),
                          icon: const Icon(Icons.ios_share_outlined),
                          label: const Text('导出个人改稿'),
                          onPressed: () {
                            Navigator.of(context).pop();
                            _exportTextDrafts();
                          },
                        ),
                      const SizedBox(height: 12),
                      Text(
                        '阅读模式',
                        style: TextStyle(
                          fontSize: 13,
                          color: palette.inkSecondary,
                        ),
                      ),
                      Wrap(
                        spacing: 8,
                        children: [
                          for (final mode in ReadingMode.values)
                            ChoiceChip(
                              key: Key('reading_mode_${mode.name}'),
                              label: Text(switch (mode) {
                                ReadingMode.translation => '纯读 · 译文',
                                ReadingMode.original => '纯读 · 原文',
                                ReadingMode.bilingual => '双语对照',
                              }),
                              selected: s.readingMode == mode,
                              onSelected: (_) => _updateReadingLayout(
                                s.copyWith(readingMode: mode),
                              ),
                            ),
                        ],
                      ),
                      if (widget.book.editions.isNotEmpty) ...[
                        Row(
                          children: [
                            const Expanded(child: Text('译文语言')),
                            DropdownButton<String>(
                              key: const Key('language_selector_button'),
                              value: activeLanguage,
                              onChanged: (language) {
                                if (language == null ||
                                    language == activeLanguage) {
                                  return;
                                }
                                final choices = widget.book.editionsForLanguage(
                                  language,
                                );
                                if (choices.isEmpty) return;
                                final selected =
                                    choices.contains(widget.book.defaultEdition)
                                    ? widget.book.defaultEdition
                                    : choices.last;
                                _selectEdition(selected);
                                Navigator.of(context).pop();
                              },
                              items: widget.book.languageGroups
                                  .map(
                                    (language) => DropdownMenuItem(
                                      value: language,
                                      child: Text(bookLanguageLabel(language)),
                                    ),
                                  )
                                  .toList(),
                            ),
                          ],
                        ),
                        Row(
                          children: [
                            const Expanded(child: Text('版次')),
                            DropdownButton<String>(
                              key: const Key('edition_selector_button'),
                              value: languageEditions.contains(_edition)
                                  ? _edition
                                  : languageEditions.firstOrNull,
                              onChanged: (ed) {
                                if (ed != null) {
                                  _selectEdition(ed);
                                  Navigator.of(context).pop();
                                }
                              },
                              items: languageEditions
                                  .map(
                                    (ed) => DropdownMenuItem(
                                      value: ed,
                                      child: Text(ed),
                                    ),
                                  )
                                  .toList(),
                            ),
                          ],
                        ),
                      ],
                      SwitchListTile(
                        key: const Key('reader_reference_switch'),
                        contentPadding: EdgeInsets.zero,
                        title: const Text('参照区'),
                        value: s.referenceEnabled,
                        onChanged: (value) {
                          ctrl.updateSettings(
                            s.copyWith(referenceEnabled: value),
                          );
                          setState(() {
                            _referenceExpanded = value;
                            if (value && _wideReader) {
                              _toolsOpen = true;
                              _toolsEverOpened = true;
                            } else if (!_aiOpen) {
                              _toolsOpen = false;
                            }
                          });
                        },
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
                              value: s.fontSize.clamp(14.0, 28.0).toDouble(),
                              min: 14,
                              max: 28,
                              divisions: 14,
                              onChanged: (v) =>
                                  _updateReadingLayout(s.copyWith(fontSize: v)),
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
                              value: s.lineHeight.clamp(1.3, 2.2).toDouble(),
                              min: 1.3,
                              max: 2.2,
                              divisions: 18,
                              onChanged: (v) => _updateReadingLayout(
                                s.copyWith(lineHeight: v),
                              ),
                            ),
                          ),
                        ],
                      ),
                      ExpansionTile(
                        key: const Key('reader_advanced_typography'),
                        tilePadding: EdgeInsets.zero,
                        title: const Text('高级设置'),
                        initiallyExpanded: s.advancedReadingOpen,
                        onExpansionChanged: (value) => ctrl.updateSettings(
                          ctrl.settings.copyWith(advancedReadingOpen: value),
                        ),
                        children: [
                          const Divider(),
                          SwitchListTile(
                            contentPadding: EdgeInsets.zero,
                            title: const Text('墨水屏模式'),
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
                              onChanged: (v) => ctrl.updateSettings(
                                s.copyWith(einkPaginated: v),
                              ),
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
                              children: const <int>[0, 3, 5, 10].map((
                                interval,
                              ) {
                                final selected =
                                    s.einkFullRefreshEvery == interval;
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
                            subtitle: const Text('自备 API'),
                            value: ctrl.aiConfig.enabled,
                            onChanged: (enabled) {
                              ctrl.setAiEnabled(enabled);
                              if (!enabled) {
                                setState(() {
                                  _aiOpen = false;
                                  _clearAiSelection();
                                  if (!_referenceExpanded || !_wideReader) {
                                    _toolsOpen = false;
                                  }
                                });
                              }
                            },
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

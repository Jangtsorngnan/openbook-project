import 'dart:io';

import 'package:flutter/material.dart';

import '../services/catalog_service.dart';
import '../services/local_import_service.dart';

import '../models/ai_config.dart';
import '../models/book_models.dart';
import '../models/reader_models.dart';
import '../state/app_controller.dart';
import '../theme/app_theme.dart';
import '../widgets/book_cover.dart';
import '../widgets/book_metadata_dialog.dart';
import 'ai_companion_screen.dart';
import 'git_sync_screen.dart';
import 'reader_screen.dart';

class BookshelfScreen extends StatefulWidget {
  const BookshelfScreen({
    super.key,
    required this.controller,
    this.localImport = const LocalImportService(),
  });

  final AppController controller;
  final LocalImportService localImport;

  @override
  State<BookshelfScreen> createState() => _BookshelfScreenState();
}

class _BookshelfScreenState extends State<BookshelfScreen> {
  late final TextEditingController _searchController;
  bool _advancedSearch = false;
  bool _favoritesOnly = false;
  bool _importBusy = false;

  @override
  void initState() {
    super.initState();
    _searchController = TextEditingController(
      text: widget.controller.searchQuery,
    );
  }

  @override
  void dispose() {
    _searchController.dispose();
    super.dispose();
  }

  Future<void> _openBook(
    BookSummary book, {
    String? chapterId,
    String? blockId,
  }) async {
    await Navigator.of(context).push(
      OpenBookTheme.route<void>(
        einkMode: widget.controller.settings.einkMode,
        builder: (_) => ReaderScreen(
          controller: widget.controller,
          book: book,
          initialChapterId: chapterId,
          initialBlockId: blockId,
        ),
      ),
    );
    if (mounted) setState(() {});
  }

  void _openGitSync({bool settings = false}) {
    Navigator.of(context).push(
      OpenBookTheme.route<void>(
        einkMode: widget.controller.settings.einkMode,
        builder: (_) => GitSyncScreen(
          controller: widget.controller,
          showSourceSettings: settings,
        ),
      ),
    );
  }

  Future<void> _openAiCompanion({BookSummary? focusBook}) async {
    if (!widget.controller.aiConfig.enabled) return;
    final jump = await Navigator.of(context).push<CitationJumpTarget>(
      OpenBookTheme.route<CitationJumpTarget>(
        einkMode: widget.controller.settings.einkMode,
        builder: (_) => AiCompanionScreen(
          controller: widget.controller,
          currentBook: focusBook,
        ),
      ),
    );
    if (jump == null || !mounted) return;
    final targetBook = widget.controller.books
        .where((b) => b.id == jump.bookId)
        .firstOrNull;
    if (targetBook == null) return;
    await _openBook(
      targetBook,
      chapterId: jump.chapterId,
      blockId: jump.blockId,
    );
  }

  Future<void> _toggleFavorite(String id, String title) async {
    try {
      await widget.controller.toggleFavorite(id, title);
    } catch (_) {
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(const SnackBar(content: Text('收藏保存失败，请重试')));
      }
    }
  }

  void _showBookActions(BookSummary book) {
    final eink = widget.controller.settings.einkMode;
    final palette = OpenBookPalette.resolve(context, einkMode: eink);
    showModalBottomSheet<void>(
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
            if (book.catalogSource != null)
              ListTile(
                leading: const Icon(Icons.download_done_outlined),
                title: const Text('移除下载'),
                subtitle: Text('来源：${book.catalogSource}'),
                onTap: () async {
                  Navigator.of(ctx).pop();
                  final ok = await showDialog<bool>(
                    context: context,
                    builder: (dialog) => AlertDialog(
                      title: Text('移除《${book.title}》的离线副本？'),
                      content: const Text('保留阅读进度。有本地修改时不会删除。'),
                      actions: [
                        TextButton(
                          onPressed: () => Navigator.pop(dialog, false),
                          child: const Text('取消'),
                        ),
                        TextButton(
                          onPressed: () => Navigator.pop(dialog, true),
                          child: const Text('移除'),
                        ),
                      ],
                    ),
                  );
                  if (ok != true || !mounted) return;
                  try {
                    await const CatalogService().remove(
                      Directory(book.dirPath),
                      booksDir: widget.controller.storage.booksDir,
                    );
                    await widget.controller.reloadBooks();
                  } catch (e) {
                    if (mounted)
                      ScaffoldMessenger.of(context)
                          .showSnackBar(SnackBar(content: Text(e.toString())));
                  }
                },
              ),
            if (widget.controller.aiConfig.enabled)
              ListTile(
                leading: Icon(
                  Icons.auto_awesome_outlined,
                  color: palette.accent,
                ),
                title: Text(
                  'AI 伴读与研读《${book.title}》',
                  style: TextStyle(
                    fontSize: 14.5,
                    fontWeight: FontWeight.w600,
                    color: palette.ink,
                  ),
                ),
                onTap: () {
                  Navigator.of(ctx).pop();
                  _openAiCompanion(focusBook: book);
                },
              ),
            ListTile(
              leading: Icon(
                widget.controller.isFavorite(book.id)
                    ? Icons.star
                    : Icons.star_border,
              ),
              title: Text(
                widget.controller.isFavorite(book.id) ? '取消收藏' : '收藏到个人书架',
              ),
              onTap: () {
                Navigator.of(ctx).pop();
                _toggleFavorite(book.id, book.title);
              },
            ),
            ListTile(
              key: Key('edit_meta_${book.id}'),
              leading: Icon(Icons.edit_outlined, color: palette.ink),
              title: Text(
                '编辑作者 / ISBN / 分类标签',
                style: TextStyle(fontSize: 14.5, color: palette.ink),
              ),
              onTap: () {
                Navigator.of(ctx).pop();
                _editBookMetadata(book);
              },
            ),
          ],
        ),
      ),
    );
  }

  Future<void> _importPrivateBook() async {
    if (_importBusy) return;
    setState(() => _importBusy = true);
    try {
      final archive = await widget.localImport.pickArchive();
      if (archive == null || !mounted) return;
      final names = await widget.localImport.importArchive(
        archive,
        booksDir: widget.controller.storage.booksDir,
      );
      await widget.controller.reloadBooks();
      if (!mounted) return;
      setState(() {
        _favoritesOnly = false;
        _searchController.clear();
        widget.controller.clearSearch();
      });
      ScaffoldMessenger.of(context)
          .showSnackBar(SnackBar(content: Text('已添加 ${names.length} 本私人书籍')));
    } catch (error) {
      if (mounted)
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text('导入失败：$error')));
    } finally {
      if (mounted) setState(() => _importBusy = false);
    }
  }

  Future<void> _showReadingSettings() => showDialog<void>(
    context: context,
    builder: (context) => ListenableBuilder(
      listenable: widget.controller,
      builder: (context, _) {
        final ctrl = widget.controller;
        return AlertDialog(
          title: const Text('阅读设置'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              SwitchListTile(
                key: const Key('shelf_eink_switch'),
                contentPadding: EdgeInsets.zero,
                title: const Text('墨水屏模式'),
                value: ctrl.settings.einkMode,
                onChanged: (_) => ctrl.toggleEinkMode(),
              ),
              SwitchListTile(
                key: const Key('shelf_dark_switch'),
                title: const Text('深色主题'),
                value: ctrl.settings.darkThemeEnabled,
                onChanged: (value) => ctrl.updateSettings(
                  ctrl.settings.copyWith(darkThemeEnabled: value),
                ),
              ),
              SwitchListTile(
                key: const Key('shelf_ai_switch'),
                title: const Text('AI 伴读'),
                subtitle: const Text('自备 API'),
                value: ctrl.aiConfig.enabled,
                onChanged: ctrl.setAiEnabled,
              ),
              ListTile(
                key: const Key('shelf_import_local'),
                contentPadding: EdgeInsets.zero,
                title: const Text('导入本地书稿'),
                subtitle: const Text('OpenBook ZIP · 仅私人书架'),
                trailing: const Icon(Icons.chevron_right),
                enabled: !_importBusy,
                onTap: () {
                  Navigator.of(context).pop();
                  _importPrivateBook();
                },
              ),
              if (ctrl.aiConfig.enabled)
                ListTile(
                  key: const Key('shelf_ai_button'),
                  contentPadding: EdgeInsets.zero,
                  title: const Text('AI 伴读与深度研究'),
                  trailing: const Icon(Icons.chevron_right),
                  onTap: () {
                    Navigator.of(context).pop();
                    _openAiCompanion();
                  },
                ),
            ],
          ),
          actions: <Widget>[
            TextButton(
              onPressed: () => Navigator.of(context).pop(),
              child: const Text('完成'),
            ),
          ],
        );
      },
    ),
  );

  Future<void> _editBookMetadata(BookSummary book) async {
    final result = await BookMetadataDialog.show(
      context,
      book: book,
      einkMode: widget.controller.settings.einkMode,
    );
    if (result == null || !mounted) return;
    await widget.controller.updateBookMetadata(
      book: book,
      author: result.author,
      isbn: result.isbn,
      tags: result.tags,
    );
    if (!mounted) return;
    ScaffoldMessenger.of(context)
        .showSnackBar(SnackBar(content: Text('已保存《${book.title}》信息与标签')));
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: widget.controller,
      builder: (context, _) {
        final ctrl = widget.controller;
        final eink = ctrl.settings.einkMode;
        final palette = OpenBookPalette.resolve(context, einkMode: eink);
        final books = _favoritesOnly
            ? ctrl.filteredBooks
                  .where((book) => ctrl.isFavorite(book.id))
                  .toList()
            : ctrl.filteredBooks;
        final unavailable = _favoritesOnly
            ? ctrl.favorites.entries.where(
                (favorite) =>
                    !ctrl.books.any((book) => book.id == favorite.key),
              )
            : const <MapEntry<String, String>>[];
        final missingFavorites = unavailable.toList();
        final tagCounts = ctrl.presetTagCounts;
        final hasQuery = ctrl.searchQuery.trim().isNotEmpty;

        return Scaffold(
          appBar: AppBar(
            titleSpacing: 16,
            title: Row(
              children: <Widget>[
                Container(
                  width: 28,
                  height: 28,
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    color: eink ? Colors.black : palette.accent,
                    borderRadius: eink
                        ? BorderRadius.zero
                        : BorderRadius.circular(7),
                  ),
                  child: const Text(
                    '书',
                    style: TextStyle(
                      color: Colors.white,
                      fontSize: 15,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                ),
                const SizedBox(width: 9),
                Flexible(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      const Text('OpenBook', overflow: TextOverflow.ellipsis),
                      Text(
                        _favoritesOnly
                            ? '收藏 · ${ctrl.favorites.length} 本'
                            : '私人书架 · ${ctrl.books.length} 本',
                        style: TextStyle(
                          fontSize: 11,
                          fontWeight: FontWeight.w400,
                          color: palette.inkSecondary,
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ),
            actions: <Widget>[
              _HeaderActionChip(
                key: const Key('shelf_reading_settings_button'),
                icon: Icons.tune,
                label: '设置',
                active: false,
                einkMode: eink,
                onTap: _showReadingSettings,
              ),
              const SizedBox(width: 6),
              IconButton(
                tooltip: _favoritesOnly ? '所有本机书籍' : '我的收藏',
                icon: Icon(_favoritesOnly ? Icons.star : Icons.star_border),
                onPressed: () => setState(() {
                  _favoritesOnly = !_favoritesOnly;
                  _searchController.clear();
                  ctrl.clearSearch();
                }),
              ),
              _HeaderActionChip(
                key: const Key('git_sync_button'),
                icon: Icons.cloud_download_outlined,
                label: '公共书库',
                active: false,
                einkMode: eink,
                onTap: _openGitSync,
              ),
              const SizedBox(width: 12),
            ],
            bottom: PreferredSize(
              preferredSize: const Size.fromHeight(1),
              child: Container(height: 1, color: palette.border),
            ),
          ),
          body: ctrl.isLoading
              ? const Center(child: CircularProgressIndicator())
              : Column(
                  children: <Widget>[
                    _buildSearchSection(ctrl, palette, eink),
                    if (_advancedSearch)
                      _buildTagFilterBar(ctrl, palette, eink, tagCounts),
                    Container(height: 1, color: palette.border),
                    if (missingFavorites.isNotEmpty)
                      ExpansionTile(
                        title: Text('${missingFavorites.length} 本收藏待下载'),
                        children: [
                          ConstrainedBox(
                            constraints: const BoxConstraints(maxHeight: 180),
                            child: ListView.builder(
                              shrinkWrap: true,
                              itemCount: missingFavorites.length,
                              itemBuilder: (context, index) {
                                final favorite = missingFavorites[index];
                                return ListTile(
                                  title: Text(favorite.value),
                                  trailing: TextButton(
                                    onPressed: () => _toggleFavorite(
                                      favorite.key,
                                      favorite.value,
                                    ),
                                    child: const Text('取消收藏'),
                                  ),
                                );
                              },
                            ),
                          ),
                        ],
                      ),
                    Expanded(
                      child: hasQuery
                          ? _buildSearchResults(ctrl, palette, eink)
                          : _buildBooksGrid(ctrl, books, palette, eink),
                    ),
                  ],
                ),
        );
      },
    );
  }

  Widget _buildSearchSection(
    AppController ctrl,
    OpenBookPalette palette,
    bool eink,
  ) {
    return Container(
      color: palette.background,
      padding: const EdgeInsets.fromLTRB(14, 10, 14, 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Row(
            children: <Widget>[
              Expanded(
                child: TextField(
                  key: const Key('search_input'),
                  controller: _searchController,
                  textInputAction: TextInputAction.search,
                  onChanged: (value) => ctrl.setSearchQuery(value),
                  onSubmitted: (_) {
                    if (ctrl.searchMode == SearchMode.semantic) {
                      ctrl.runSemanticSearch();
                    }
                  },
                  style: TextStyle(fontSize: 14, color: palette.ink),
                  decoration: InputDecoration(
                    isDense: true,
                    hintText: ctrl.searchMode == SearchMode.exact
                        ? '搜书'
                        : '自然语言语义检索（需连接服务器）…',
                    hintStyle: TextStyle(
                      fontSize: 13.5,
                      color: eink ? Colors.black : palette.inkSecondary,
                    ),
                    prefixIcon: Icon(
                      Icons.search,
                      size: 19,
                      color: palette.ink,
                    ),
                    suffixIcon: _searchController.text.isNotEmpty
                        ? IconButton(
                            key: const Key('clear_search_button'),
                            icon: Icon(
                              Icons.close,
                              size: 18,
                              color: palette.ink,
                            ),
                            onPressed: () {
                              _searchController.clear();
                              ctrl.clearSearch();
                            },
                          )
                        : null,
                  ),
                ),
              ),
              const SizedBox(width: 8),
              IconButton(
                key: const Key('advanced_search_toggle'),
                tooltip: _advancedSearch ? '收起高级搜索' : '高级搜索',
                onPressed: () =>
                    setState(() => _advancedSearch = !_advancedSearch),
                icon: Icon(
                  _advancedSearch
                      ? Icons.filter_alt
                      : Icons.filter_alt_outlined,
                ),
              ),
            ],
          ),
          if (!_advancedSearch &&
              (ctrl.searchMode == SearchMode.semantic ||
                  ctrl.exactField != ExactSearchField.metadata ||
                  ctrl.selectedTags.isNotEmpty ||
                  ctrl.selectedLanguage != null))
            TextButton(
              key: const Key('active_search_filters'),
              onPressed: () => setState(() => _advancedSearch = true),
              child: const Text('高级筛选已启用'),
            ),
          if (_advancedSearch) ...[
            const SizedBox(height: 8),
            _SearchModeSwitch(
              mode: ctrl.searchMode,
              einkMode: eink,
              onChanged: (mode) => ctrl.setSearchMode(mode),
            ),
            const SizedBox(height: 8),
            if (ctrl.searchMode == SearchMode.exact)
              SingleChildScrollView(
                scrollDirection: Axis.horizontal,
                child: Row(
                  children: ExactSearchField.values.map((field) {
                    final selected = ctrl.exactField == field;
                    return Padding(
                      padding: const EdgeInsets.only(right: 6),
                      child: _CompactChoiceChip(
                        key: Key('exact_field_${field.name}'),
                        label: _exactFieldLabel(field),
                        selected: selected,
                        einkMode: eink,
                        onTap: () => ctrl.setExactField(field),
                      ),
                    );
                  }).toList(),
                ),
              )
            else
              Row(
                children: <Widget>[
                  Expanded(
                    child: Text(
                      ctrl.settings.hasSemanticServer
                          ? '语义服务：${ctrl.settings.semanticServerUrl}'
                          : '未配置远程语义服务（公共书库 → 其他书库与服务）',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontSize: 12,
                        color: palette.inkSecondary,
                      ),
                    ),
                  ),
                  const SizedBox(width: 8),
                  if (ctrl.settings.hasSemanticServer)
                    OutlinedButton(
                      key: const Key('run_semantic_search_button'),
                      onPressed: () => ctrl.runSemanticSearch(),
                      style: OutlinedButton.styleFrom(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 10,
                          vertical: 4,
                        ),
                        minimumSize: Size.zero,
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      ),
                      child: const Text('执行检索', style: TextStyle(fontSize: 12)),
                    )
                  else
                    OutlinedButton(
                      onPressed: _openGitSync,
                      style: OutlinedButton.styleFrom(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 10,
                          vertical: 4,
                        ),
                        minimumSize: Size.zero,
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      ),
                      child: const Text('去配置', style: TextStyle(fontSize: 12)),
                    ),
                ],
              ),
            if (ctrl.searchMode == SearchMode.exact &&
                ctrl.availableLanguages.isNotEmpty)
              Row(
                children: [
                  Text(
                    '语言',
                    style: TextStyle(fontSize: 12, color: palette.inkSecondary),
                  ),
                  const SizedBox(width: 8),
                  DropdownButton<String>(
                    key: const Key('shelf_language_filter'),
                    isDense: true,
                    value: ctrl.selectedLanguage ?? '',
                    items: [
                      const DropdownMenuItem(value: '', child: Text('不限')),
                      for (final language in ctrl.availableLanguages)
                        DropdownMenuItem(
                          value: language,
                          child: Text(
                            ctrl.availableLanguages
                                        .where(
                                          (it) =>
                                              bookLanguageLabel(it) ==
                                              bookLanguageLabel(language),
                                        )
                                        .length >
                                    1
                                ? '${bookLanguageLabel(language)} ($language)'
                                : bookLanguageLabel(language),
                          ),
                        ),
                    ],
                    onChanged: (language) =>
                        ctrl.setLanguage(language == '' ? null : language),
                  ),
                ],
              ),
          ],
        ],
      ),
    );
  }

  Widget _buildTagFilterBar(
    AppController ctrl,
    OpenBookPalette palette,
    bool eink,
    Map<String, int> tagCounts,
  ) {
    final selected = ctrl.selectedTags;
    return Container(
      width: double.infinity,
      color: palette.background,
      padding: const EdgeInsets.fromLTRB(14, 0, 14, 10),
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: Row(
          children: <Widget>[
            _CompactChoiceChip(
              key: const Key('tag_chip_all'),
              label: '全部 (${ctrl.books.length})',
              selected: selected.isEmpty,
              einkMode: eink,
              onTap: () => ctrl.clearTags(),
            ),
            ...kPresetTags.map((tag) {
              final count = tagCounts[tag] ?? 0;
              final isSelected = selected.contains(tag);
              return Padding(
                padding: const EdgeInsets.only(left: 6),
                child: _CompactChoiceChip(
                  key: Key('tag_chip_$tag'),
                  label: '$tag ($count)',
                  selected: isSelected,
                  einkMode: eink,
                  onTap: () => ctrl.toggleTag(tag),
                ),
              );
            }),
            if (selected.isNotEmpty) ...<Widget>[
              const SizedBox(width: 6),
              _CompactChoiceChip(
                key: const Key('clear_tags_button'),
                label: '清除筛选',
                selected: false,
                einkMode: eink,
                onTap: () => ctrl.clearTags(),
              ),
            ],
          ],
        ),
      ),
    );
  }

  Widget _buildBooksGrid(
    AppController ctrl,
    List<BookSummary> books,
    OpenBookPalette palette,
    bool eink,
  ) {
    if (books.isEmpty) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Icon(
                Icons.menu_book_outlined,
                size: 40,
                color: palette.inkSecondary,
              ),
              const SizedBox(height: 12),
              Text(
                ctrl.selectedTags.isNotEmpty
                    ? '当前标签筛选下暂无匹配书目'
                    : ctrl.selectedLanguage != null
                    ? '当前语言筛选下暂无匹配书目'
                    : _favoritesOnly
                    ? '长按书籍即可加入收藏'
                    : '私人书架为空',
                style: TextStyle(
                  fontSize: 15,
                  fontWeight: FontWeight.w600,
                  color: palette.ink,
                ),
              ),
              const SizedBox(height: 12),
              if (ctrl.selectedTags.isNotEmpty || ctrl.selectedLanguage != null)
                OutlinedButton(
                  onPressed: () {
                    ctrl.clearTags();
                    ctrl.setLanguage(null);
                  },
                  child: const Text('显示全部书籍'),
                )
              else if (_favoritesOnly)
                OutlinedButton(
                  onPressed: () => setState(() => _favoritesOnly = false),
                  child: const Text('查看本机书籍'),
                )
              else
                FilledButton.icon(
                  onPressed: _openGitSync,
                  icon: const Icon(Icons.cloud_download_outlined, size: 18),
                  label: const Text('浏览公共书库'),
                ),
            ],
          ),
        ),
      );
    }

    return LayoutBuilder(
      builder: (context, constraints) {
        final width = constraints.maxWidth;
        final crossAxisCount = width >= 900
            ? 4
            : width >= 620
            ? 3
            : 2;

        return GridView.builder(
          padding: const EdgeInsets.fromLTRB(14, 14, 14, 24),
          gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
            crossAxisCount: crossAxisCount,
            mainAxisSpacing: 12,
            crossAxisSpacing: 12,
            childAspectRatio: 0.64,
          ),
          itemCount: books.length,
          itemBuilder: (context, index) {
            final book = books[index];
            return _BookCard(
              book: book,
              einkMode: eink,
              onOpen: () => _openBook(book),
              onLongPress: () => _showBookActions(book),
            );
          },
        );
      },
    );
  }

  Widget _buildSearchResults(
    AppController ctrl,
    OpenBookPalette palette,
    bool eink,
  ) {
    if (ctrl.searchMode == SearchMode.semantic) {
      return _buildSemanticResults(ctrl, palette, eink);
    }

    final hits = _favoritesOnly
        ? ctrl.exactHits.where((hit) => ctrl.isFavorite(hit.book.id)).toList()
        : ctrl.exactHits;
    if (hits.isEmpty) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Icon(Icons.search_off, size: 36, color: palette.inkSecondary),
              const SizedBox(height: 10),
              Text(
                '未找到包含「${ctrl.searchQuery.trim()}」的本地书目或段落',
                textAlign: TextAlign.center,
                style: TextStyle(fontSize: 14, color: palette.ink),
              ),
              const SizedBox(height: 6),
              Text(
                '可尝试切换检索范围或清除标签筛选',
                style: TextStyle(fontSize: 12, color: palette.inkSecondary),
              ),
            ],
          ),
        ),
      );
    }

    return ListView.separated(
      padding: const EdgeInsets.fromLTRB(14, 12, 14, 24),
      itemCount: hits.length + 1,
      separatorBuilder: (_, _) => const SizedBox(height: 10),
      itemBuilder: (context, index) {
        if (index == 0) {
          return Wrap(
            spacing: 10,
            runSpacing: 4,
            alignment: WrapAlignment.spaceBetween,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: <Widget>[
              Text(
                '离线精确命中 ${hits.length} 条结果',
                style: TextStyle(
                  fontSize: 12.5,
                  fontWeight: FontWeight.w600,
                  color: palette.inkSecondary,
                ),
              ),
              Text(
                '优先级：ISBN > 书名 > 作者 > 正文',
                style: TextStyle(fontSize: 11, color: palette.inkSecondary),
              ),
            ],
          );
        }

        final hit = hits[index - 1];
        return InkWell(
          onTap: () => _openBook(
            hit.book,
            chapterId: hit.chapterId,
            blockId: hit.blockId,
          ),
          child: Container(
            padding: const EdgeInsets.all(12),
            decoration: BoxDecoration(
              color: palette.surface,
              borderRadius: eink
                  ? BorderRadius.zero
                  : BorderRadius.circular(10),
              border: Border.all(color: palette.border, width: 1),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    Expanded(
                      child: Text(
                        hit.book.title,
                        style: TextStyle(
                          fontSize: 15,
                          fontWeight: FontWeight.w700,
                          color: palette.ink,
                        ),
                      ),
                    ),
                    Wrap(
                      spacing: 4,
                      children: hit.matchedFields.map((f) {
                        return Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 6,
                            vertical: 2,
                          ),
                          decoration: BoxDecoration(
                            color: eink ? Colors.black : palette.surfaceMuted,
                            border: Border.all(color: palette.border),
                            borderRadius: eink
                                ? BorderRadius.zero
                                : BorderRadius.circular(4),
                          ),
                          child: Text(
                            _exactFieldLabel(f),
                            style: TextStyle(
                              fontSize: 10.5,
                              fontWeight: FontWeight.w700,
                              color: eink ? Colors.white : palette.accent,
                            ),
                          ),
                        );
                      }).toList(),
                    ),
                  ],
                ),
                const SizedBox(height: 4),
                Text(
                  [
                    if (hit.book.author.isNotEmpty) '作者：${hit.book.author}',
                    if (hit.book.isbn.isNotEmpty) 'ISBN：${hit.book.isbn}',
                    if (hit.chapterId != null)
                      '章节：${hit.chapterTitle ?? hit.chapterId}',
                  ].join('  ·  '),
                  style: TextStyle(fontSize: 12, color: palette.inkSecondary),
                ),
                if (hit.snippet != null && hit.snippet!.isNotEmpty) ...<Widget>[
                  const SizedBox(height: 8),
                  _HighlightedSnippet(
                    text: hit.snippet!,
                    query: hit.query,
                    einkMode: eink,
                  ),
                ],
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _buildSemanticResults(
    AppController ctrl,
    OpenBookPalette palette,
    bool eink,
  ) {
    if (ctrl.isSearching) {
      return const Center(child: CircularProgressIndicator());
    }
    if (ctrl.searchError != null) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Icon(Icons.hub_outlined, size: 36, color: palette.inkSecondary),
              const SizedBox(height: 10),
              Text(
                ctrl.searchError!,
                textAlign: TextAlign.center,
                style: TextStyle(fontSize: 13.5, color: palette.ink),
              ),
              const SizedBox(height: 12),
              OutlinedButton(
                onPressed: () => _openGitSync(settings: true),
                child: const Text('配置远程语义检索服务'),
              ),
            ],
          ),
        ),
      );
    }
    final semanticHits = _favoritesOnly
        ? ctrl.semanticHits
              .where((hit) => ctrl.isFavorite(hit.localBook?.id ?? hit.bookKey))
              .toList()
        : ctrl.semanticHits;
    if (semanticHits.isEmpty) {
      return Center(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Text(
              '点击「执行检索」或回车查询远程语义向量结果',
              style: TextStyle(fontSize: 13.5, color: palette.inkSecondary),
            ),
            const SizedBox(height: 10),
            FilledButton(
              onPressed: () => ctrl.runSemanticSearch(),
              child: const Text('发起语义向量检索'),
            ),
          ],
        ),
      );
    }

    return ListView.separated(
      padding: const EdgeInsets.fromLTRB(14, 12, 14, 24),
      itemCount: semanticHits.length,
      separatorBuilder: (_, _) => const SizedBox(height: 10),
      itemBuilder: (context, index) {
        final hit = semanticHits[index];
        return InkWell(
          onTap: hit.localBook != null
              ? () => _openBook(
                  hit.localBook!,
                  chapterId: hit.chapterId,
                  blockId: hit.blockId,
                )
              : null,
          child: Container(
            padding: const EdgeInsets.all(12),
            decoration: BoxDecoration(
              color: palette.surface,
              borderRadius: eink
                  ? BorderRadius.zero
                  : BorderRadius.circular(10),
              border: Border.all(color: palette.border),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    Expanded(
                      child: Text(
                        hit.bookTitle,
                        style: TextStyle(
                          fontSize: 15,
                          fontWeight: FontWeight.w700,
                          color: palette.ink,
                        ),
                      ),
                    ),
                    Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 7,
                        vertical: 2,
                      ),
                      decoration: BoxDecoration(
                        color: eink ? Colors.black : palette.accent,
                        borderRadius: eink
                            ? BorderRadius.zero
                            : BorderRadius.circular(4),
                      ),
                      child: Text(
                        '相关度 ${hit.percentScore}%',
                        style: const TextStyle(
                          fontSize: 11,
                          fontWeight: FontWeight.w700,
                          color: Colors.white,
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 4),
                Text(
                  [
                    if (hit.author.isNotEmpty) hit.author,
                    if (hit.chapterTitle != null) hit.chapterTitle!,
                    if (hit.localBook != null) '点击直达本地段落' else '远程书库条目',
                  ].join(' · '),
                  style: TextStyle(fontSize: 12, color: palette.inkSecondary),
                ),
                if (hit.snippet.isNotEmpty) ...<Widget>[
                  const SizedBox(height: 6),
                  Text(
                    hit.snippet,
                    maxLines: 3,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontSize: 13.5,
                      height: 1.5,
                      color: palette.ink,
                    ),
                  ),
                ],
              ],
            ),
          ),
        );
      },
    );
  }

  String _exactFieldLabel(ExactSearchField field) {
    switch (field) {
      case ExactSearchField.metadata:
        return '书目';
      case ExactSearchField.all:
        return '全部含正文';
      case ExactSearchField.title:
        return '书名';
      case ExactSearchField.author:
        return '作者';
      case ExactSearchField.isbn:
        return 'ISBN';
      case ExactSearchField.tag:
        return '标签';
      case ExactSearchField.content:
        return '正文';
    }
  }
}

class _BookCard extends StatelessWidget {
  const _BookCard({
    required this.book,
    required this.einkMode,
    required this.onOpen,
    required this.onLongPress,
  });

  final BookSummary book;
  final bool einkMode;
  final VoidCallback onOpen;
  final VoidCallback? onLongPress;

  @override
  Widget build(BuildContext context) {
    final palette = OpenBookPalette.resolve(context, einkMode: einkMode);

    final textStyle = TextStyle(fontSize: 11.5, color: palette.inkSecondary);
    final hiddenCount = book.translationLanguageLabels.length - 2;
    final languages = book.languageSummary(maxTranslations: 2);
    return GestureDetector(
      key: Key('book_card_${book.id}'),
      onTap: onOpen,
      onLongPress: onLongPress,
      child: Container(
        decoration: BoxDecoration(
          color: palette.surface,
          borderRadius: einkMode
              ? BorderRadius.zero
              : BorderRadius.circular(12),
          border: Border.all(color: palette.border, width: 1),
        ),
        padding: const EdgeInsets.all(9),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Expanded(
              child: Center(
                child: BookCoverWidget(book: book, einkMode: einkMode),
              ),
            ),
            const SizedBox(height: 8),
            Text(
              book.title,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontSize: 14,
                fontWeight: FontWeight.w700,
                color: palette.ink,
              ),
            ),
            const SizedBox(height: 2),
            Row(
              children: [
                Expanded(
                  child: Text(
                    [
                      book.author.isNotEmpty ? book.author : '佚名',
                      ?book.catalogSource,
                    ].join(' · '),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: textStyle,
                  ),
                ),
                if (languages.isNotEmpty) ...[
                  const SizedBox(width: 4),
                  Flexible(
                    flex: 3,
                    child: Text(
                      languages,
                      key: Key('book_languages_${book.id}'),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: textStyle,
                    ),
                  ),
                ],
                if (hiddenCount > 0)
                  InkWell(
                    key: Key('book_more_languages_${book.id}'),
                    onTap: () => showDialog<void>(
                      context: context,
                      builder: (context) => AlertDialog(
                        title: Text(book.title),
                        content: Text(book.languageSummary()),
                        actions: [
                          TextButton(
                            onPressed: () => Navigator.of(context).pop(),
                            child: const Text('关闭'),
                          ),
                        ],
                      ),
                    ),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 3,
                        vertical: 4,
                      ),
                      child: Text('+$hiddenCount', style: textStyle),
                    ),
                  ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _HeaderActionChip extends StatelessWidget {
  const _HeaderActionChip({
    super.key,
    required this.icon,
    required this.label,
    required this.active,
    required this.einkMode,
    required this.onTap,
  });

  final IconData icon;
  final String label;
  final bool active;
  final bool einkMode;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final palette = OpenBookPalette.resolve(context, einkMode: einkMode);
    final bg = active ? palette.accent : palette.surface;
    final fg = active ? palette.accentForeground : palette.ink;

    return GestureDetector(
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 6),
        decoration: BoxDecoration(
          color: bg,
          borderRadius: einkMode ? BorderRadius.zero : BorderRadius.circular(8),
          border: Border.all(
            color: active ? palette.accent : palette.border,
            width: 1,
          ),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Icon(icon, size: 15, color: fg),
            const SizedBox(width: 4),
            Text(
              label,
              style: TextStyle(
                fontSize: 12,
                fontWeight: FontWeight.w700,
                color: fg,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _SearchModeSwitch extends StatelessWidget {
  const _SearchModeSwitch({
    required this.mode,
    required this.einkMode,
    required this.onChanged,
  });

  final SearchMode mode;
  final bool einkMode;
  final ValueChanged<SearchMode> onChanged;

  @override
  Widget build(BuildContext context) {
    final palette = OpenBookPalette.resolve(context, einkMode: einkMode);

    Widget segment(SearchMode target, String label) {
      final selected = mode == target;
      return GestureDetector(
        key: Key('search_mode_${target.name}'),
        onTap: () => onChanged(target),
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 9),
          color: selected ? palette.accent : palette.surface,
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

    return ClipRRect(
      borderRadius: einkMode ? BorderRadius.zero : BorderRadius.circular(9),
      child: Container(
        decoration: BoxDecoration(
          border: Border.all(color: palette.border, width: 1),
          borderRadius: einkMode ? BorderRadius.zero : BorderRadius.circular(9),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            segment(SearchMode.exact, '精确'),
            Container(width: 1, height: 34, color: palette.border),
            segment(SearchMode.semantic, '语义'),
          ],
        ),
      ),
    );
  }
}

class _CompactChoiceChip extends StatelessWidget {
  const _CompactChoiceChip({
    super.key,
    required this.label,
    required this.selected,
    required this.einkMode,
    required this.onTap,
  });

  final String label;
  final bool selected;
  final bool einkMode;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final palette = OpenBookPalette.resolve(context, einkMode: einkMode);
    return GestureDetector(
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
        decoration: BoxDecoration(
          color: selected ? palette.accent : palette.surface,
          borderRadius: einkMode
              ? BorderRadius.zero
              : BorderRadius.circular(16),
          border: Border.all(
            color: selected ? palette.accent : palette.border,
            width: 1,
          ),
        ),
        child: Text(
          label,
          style: TextStyle(
            fontSize: 12,
            fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
            color: selected ? palette.accentForeground : palette.ink,
          ),
        ),
      ),
    );
  }
}

class _HighlightedSnippet extends StatelessWidget {
  const _HighlightedSnippet({
    required this.text,
    required this.query,
    required this.einkMode,
  });

  final String text;
  final String query;
  final bool einkMode;

  @override
  Widget build(BuildContext context) {
    final palette = OpenBookPalette.resolve(context, einkMode: einkMode);
    final tokens = query
        .trim()
        .toLowerCase()
        .split(RegExp(r'\s+'))
        .where((t) => t.isNotEmpty)
        .toList();

    if (tokens.isEmpty) {
      return Text(
        text,
        style: TextStyle(fontSize: 13.5, height: 1.5, color: palette.ink),
      );
    }

    final lower = text.toLowerCase();
    final spans = <TextSpan>[];
    var cursor = 0;

    while (cursor < text.length) {
      var bestStart = -1;
      var bestLen = 0;
      for (final token in tokens) {
        final idx = lower.indexOf(token, cursor);
        if (idx >= 0 && (bestStart == -1 || idx < bestStart)) {
          bestStart = idx;
          bestLen = token.length;
        }
      }
      if (bestStart == -1) {
        spans.add(TextSpan(text: text.substring(cursor)));
        break;
      }
      if (bestStart > cursor) {
        spans.add(TextSpan(text: text.substring(cursor, bestStart)));
      }
      spans.add(
        TextSpan(
          text: text.substring(bestStart, bestStart + bestLen),
          style: TextStyle(
            backgroundColor: palette.highlightBg,
            color: einkMode ? Colors.white : palette.ink,
            fontWeight: FontWeight.w700,
          ),
        ),
      );
      cursor = bestStart + bestLen;
    }

    return RichText(
      text: TextSpan(
        style: TextStyle(
          fontSize: 13.5,
          height: 1.55,
          color: palette.ink,
          fontFamily: Theme.of(context).textTheme.bodyMedium?.fontFamily,
        ),
        children: spans,
      ),
    );
  }
}

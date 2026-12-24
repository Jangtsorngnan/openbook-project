import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_svg/flutter_svg.dart';

import '../models/book_models.dart';
import '../widgets/book_cover.dart';
import '../widgets/shelf_book_card.dart';
import 'reader_screen.dart';

import '../models/reader_models.dart';
import '../services/catalog_service.dart';
import '../services/git_sync_service.dart';
import '../state/app_controller.dart';
import '../theme/app_theme.dart';

class GitSyncScreen extends StatefulWidget {
  const GitSyncScreen({
    super.key,
    required this.controller,
    this.catalogService = const CatalogService(),
    this.showSourceSettings = false,
  });

  final AppController controller;
  final CatalogService catalogService;
  final bool showSourceSettings;

  @override
  State<GitSyncScreen> createState() => _GitSyncScreenState();
}

class _GitSyncScreenState extends State<GitSyncScreen> {
  late final TextEditingController _nameController;
  late final TextEditingController _urlController;
  late final TextEditingController _branchController;
  late final TextEditingController _tokenController;
  late final TextEditingController _serverUrlController;
  late final TextEditingController _officialCatalogController;
  late final TextEditingController _catalogSearchController;

  String _editingRepoId = '';
  bool _obscureToken = true;
  String? _serverTestResult;
  bool _testingServer = false;
  bool _catalogBusy = false;
  bool _showSourceSettings = false;
  bool _showArchiveSettings = false;
  bool _showCatalogMore = false;
  bool _catalogCached = false;
  bool _registryStale = false;
  bool _registryBusy = false;
  bool _catalogRegistered = false;
  List<GitRepoSource> _registeredSources = const [];
  String? _catalogError;
  String? _installing;
  String _catalogQuery = '';
  int _catalogGeneration = 0;
  int _registryGeneration = 0;
  GitRepoSource _catalogSource = GitRepoSource.defaultPreset();
  List<CatalogBook> _catalogBooks = const [];
  final Map<String, Future<Uint8List?>> _coverFutures = {};
  final Map<String, bool> _updateStates = {};
  Future<void> _coverQueue = Future<void>.value();

  bool _isFixedOfficial(GitRepoSource repo) =>
      (repo.id == GitRepoSource.defaultRepoId ||
          repo.id.startsWith('${GitRepoSource.defaultRepoId}-')) &&
      repo.url == GitRepoSource.defaultRepoUrl &&
      repo.branch == 'main' &&
      repo.token.isEmpty;

  GitRepoSource? get _firstCustomRepo => widget.controller.repos
      .where((repo) => !_isFixedOfficial(repo))
      .firstOrNull;

  @override
  void initState() {
    super.initState();
    _showSourceSettings = widget.showSourceSettings;
    _catalogSearchController = TextEditingController();
    final active = _firstCustomRepo;
    _editingRepoId = active?.id ?? '';
    _nameController = TextEditingController(text: active?.name ?? '自定义 Git 书库');
    _urlController = TextEditingController(text: active?.url ?? '');
    _branchController = TextEditingController(text: active?.branch ?? 'main');
    _tokenController = TextEditingController(text: active?.token ?? '');
    _serverUrlController = TextEditingController(
      text: widget.controller.settings.semanticServerUrl,
    );
    _officialCatalogController = TextEditingController(
      text: widget.controller.settings.officialCatalogUrl,
    );
    // The public library opens on the official catalog, not the last form
    // source. Opening settings alone should not issue any network request.
    if (!_showSourceSettings)
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) { _browse(_catalogSource); _refreshRegistered(); }
      });
  }

  @override
  void dispose() {
    _nameController.dispose();
    _urlController.dispose();
    _branchController.dispose();
    _tokenController.dispose();
    _serverUrlController.dispose();
    _catalogSearchController.dispose();
    _officialCatalogController.dispose();
    super.dispose();
  }

  void _loadRepoIntoForm(GitRepoSource repo) {
    setState(() {
      _editingRepoId = repo.id;
      _nameController.text = repo.name;
      _urlController.text = repo.url;
      _branchController.text = repo.branch;
      _tokenController.text = repo.token;
    });
    widget.controller.selectRepo(repo.id);
  }

  void _prepareNewRepo() {
    setState(() {
      _editingRepoId = 'repo_${DateTime.now().millisecondsSinceEpoch}';
      _nameController.text = '自定义 Git 书库';
      _urlController.text = '';
      _branchController.text = 'main';
      _tokenController.text = '';
    });
  }

  Future<void> _deleteSavedRepo(String repoId) async {
    try {
      await widget.controller.deleteRepo(repoId);
      if (!mounted ||
          widget.controller.repos.any((repo) => repo.id == repoId)) {
        return;
      }
      if (_catalogSource.id == repoId) {
        await _browse(GitRepoSource.defaultPreset());
      }
      if (_editingRepoId == repoId) {
        final active = _firstCustomRepo;
        if (active == null) {
          _prepareNewRepo();
        } else {
          _loadRepoIntoForm(active);
        }
      }
    } catch (_) {
      if (mounted) _showToast('未能删除书库源，请重试');
    }
  }

  GitRepoSource _buildSourceFromForm() {
    final name = _nameController.text.trim();
    final url = _urlController.text.trim();
    final branch = _branchController.text.trim().isEmpty
        ? 'main'
        : _branchController.text.trim();
    final existing = widget.controller.repos
        .where((r) => r.id == _editingRepoId)
        .firstOrNull;

    return GitRepoSource(
      id: _editingRepoId.isEmpty
          ? 'repo_${DateTime.now().millisecondsSinceEpoch}'
          : _editingRepoId,
      name: name.isEmpty ? 'OpenBook 书库' : name,
      url: url,
      branch: branch,
      token: _tokenController.text.trim(),
      lastSyncedAt: existing?.lastSyncedAt,
      lastBookCount: existing?.lastBookCount ?? 0,
    );
  }

  String _previewArchiveUrl() {
    final raw = _urlController.text.trim();
    if (raw.isEmpty) return '输入仓库地址后将自动解析分支 ZIP 归档链接';
    try {
      return GitSyncService.resolveArchiveUrl(
        raw,
        branch: _branchController.text.trim(),
      ).toString();
    } catch (e) {
      return e.toString();
    }
  }

  Future<void> _saveCurrentRepo() async {
    final source = _buildSourceFromForm();
    if (source.url.isEmpty) {
      _showToast('请先填写 Git 仓库或 ZIP 归档地址');
      return;
    }
    await widget.controller.saveRepo(source);
    if (!mounted) return;
    // Editing the selected custom repository invalidates its old directory.
    if (!_isFixedOfficial(_catalogSource) && _catalogSource.id == source.id) {
      await _browse(source);
    }
    _showToast('已保存书库源「${source.name}」');
  }


  Future<void> _refreshRegistered() async {
    if (_registryBusy) return;
    setState(() {
      _registryBusy=true;
      _registryGeneration++;
      if(_catalogRegistered)_coverFutures.clear();
    });
    try {
      final result = await widget.catalogService.loadRegistered(
        siteCatalogUrl:widget.controller.settings.officialCatalogUrl,
        cacheDir:widget.controller.storage.catalogCacheDir,
      );
      if(!mounted)return;
      setState(() {
        _registeredSources=result.sources;
        _registryStale=result.stale;
        if(_catalogRegistered && _registryStale) _catalogCached=true;
      });
      if(_catalogRegistered && !_registeredSources.any((s)=>s.id==_catalogSource.id&&s.url==_catalogSource.url)){
        await _browse(GitRepoSource.defaultPreset());
      }
    } catch (_) {
      if(mounted)setState((){_registryStale=true;if(_catalogRegistered)_catalogCached=true;});
    } finally {
      if(mounted)setState(()=>_registryBusy=false);
    }
  }

  Future<void> _refreshPublic() async {
    await _refreshRegistered();
    if(mounted)await _browse(_catalogSource, registered:_catalogRegistered);
  }

  Future<void> _browse(GitRepoSource source, {bool save = false,bool registered = false}) async {
    if (source.url.isEmpty) {
      _showToast('请先填写书库地址');
      return;
    }
    final controller = widget.controller;
    if (save) {
      try {
        CatalogService.catalogUri(source);
        await controller.saveRepo(source);
        _editingRepoId = source.id;
      } catch (error) {
        if (mounted) _showToast(error.toString());
        return;
      }
    }
    if (!mounted) return;
    final generation = ++_catalogGeneration;
    final sameSource =
        _catalogSource.id == source.id &&
        _catalogSource.url == source.url &&
        _catalogSource.branch == source.branch &&
        _catalogSource.name == source.name && _catalogRegistered==registered;
    setState(() {
      _catalogSource = source;
      _catalogRegistered=registered;
      _catalogBusy = true;
      _catalogError = null;
      _coverFutures.clear();
      _updateStates.clear();
      if (!sameSource) {
        _catalogBooks = const [];
        _catalogCached = false;
      }
      if (save) _showSourceSettings = false;
    });
    try {
      var cached = registered&&_registryStale;
      final books = cached
          ? await widget.catalogService.loadCached(source,controller.storage.catalogCacheDir)
          : _isFixedOfficial(source) &&
              controller.settings.officialCatalogUrl.isNotEmpty
          ? await widget.catalogService.loadOfficial(
              siteCatalogUrl: controller.settings.officialCatalogUrl,
              cacheDir: controller.storage.catalogCacheDir,
              onCached: () => cached = true,
            )
          : await widget.catalogService.load(
              source,
              cacheDir: controller.storage.catalogCacheDir,
              onCached: () => cached = true,
            );
      if (!mounted || generation != _catalogGeneration) return;
      setState(() {
        _catalogBooks = books;
        _catalogCached = cached;
      });
    } catch (error) {
      if (!mounted || generation != _catalogGeneration) return;
      setState(() {
        _catalogError = error.toString();
        if (_catalogBooks.isNotEmpty) _catalogCached = true;
      });
    } finally {
      if (mounted && generation == _catalogGeneration)
        setState(() => _catalogBusy = false);
    }
  }

  Future<Uint8List?> _previewFor(CatalogBook book) {
    if (book.coverUri == null || _catalogCached || (_catalogRegistered&&(_registryBusy||_registryStale))) return Future.value(null);
    final key = '${book.localId}:${book.digest}:${book.coverUri}';
    final existing = _coverFutures[key];
    if (existing != null) return existing;
    if (_coverFutures.length >= 40)
      _coverFutures.remove(_coverFutures.keys.first);
    final generation = _catalogGeneration, registryGeneration=_registryGeneration;
    final selectedUrl=_catalogSource.url,registered=_catalogRegistered;
    final future = _coverQueue.then<Uint8List?>((_) async {
      if (!mounted ||
          generation != _catalogGeneration ||
          selectedUrl!=_catalogSource.url || registered!=_catalogRegistered ||
          _catalogCached || (registered&&(registryGeneration!=_registryGeneration||_registryBusy||_registryStale)) ||
          !_coverFutures.containsKey(key))
        return null;
      return widget.catalogService.loadCover(book);
    });
    _coverFutures[key] = future;
    _coverQueue = future.then<void>((_) {}, onError: (Object _) {});
    return future;
  }

  Future<void> _readCatalogBook(BookSummary book) async {
    await Navigator.of(context).push(
      OpenBookTheme.route<void>(
        einkMode: widget.controller.settings.einkMode,
        builder: (_) => ReaderScreen(controller: widget.controller, book: book),
      ),
    );
    if (mounted) setState(() {});
  }

  Future<void> _installBook(CatalogBook book) async {
    if (_installing != null||_catalogCached||(_catalogRegistered&&(_registryBusy||_registryStale))) return;
    setState(() => _installing = book.localId);
    try {
      await widget.catalogService.install(
        book,
        booksDir: widget.controller.storage.booksDir,
      );
      await widget.controller.reloadBooks();
      if (mounted) _showToast('《${book.title}》已可离线阅读');
    } catch (error) {
      if (mounted) _showToast(error.toString());
    } finally {
      if (mounted)
        setState(() {
          _installing = null;
          _updateStates.clear();
        });
    }
  }

  void _toggleSourceSettings() {
    setState(() => _showSourceSettings = !_showSourceSettings);
    if (!_showSourceSettings && _catalogBooks.isEmpty && !_catalogBusy) {
      _browse(_catalogSource,registered:_catalogRegistered);
      _refreshRegistered();
    }
  }

  Widget _buildCatalogShelf(
    AppController ctrl,
    OpenBookPalette palette,
    bool eink,
    List<GitRepoSource> sources,
  ) {
    // Do not use a repository's user-controlled ID as a dropdown key:
    // an old customized preset may legitimately retain the official ID.
    final choices = <String, GitRepoSource>{
      'official': GitRepoSource.defaultPreset(),
      for(var i=0;i<_registeredSources.length;i++) 'registered-$i':_registeredSources[i],
      for (var i = 0; i < sources.length; i++) 'custom-$i': sources[i],
    };
    final selected = _isFixedOfficial(_catalogSource)
        ? 'official'
        : (choices.entries
                  .where(
                    (entry) =>
                        entry.key != 'official' &&
                        entry.key.startsWith('registered-')==_catalogRegistered &&
                        entry.value.id == _catalogSource.id &&
                        entry.value.url == _catalogSource.url &&
                        entry.value.branch == _catalogSource.branch,
                  )
                  .firstOrNull
                  ?.key ??
              'official');
    final query = _catalogQuery.trim().toLowerCase();
    final visible = _catalogBooks
        .where(
          (book) =>
              query.isEmpty ||
              [
                book.title,
                book.author,
                book.languages,
              ].any((value) => value.toLowerCase().contains(query)),
        )
        .toList();
    final interactionLocked = ctrl.isSyncing || _installing != null || (_catalogRegistered&&_registryBusy);
    final busy = _catalogBusy || interactionLocked;
    final installedById = {
      for (final book in ctrl.books.where((book) => book.catalogSource != null))
        book.id: book,
    };
    return Column(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(14, 10, 14, 4),
          child: Row(
            children: [
              Expanded(
                child: DropdownButton<String>(
                  key: const Key('public_source_picker'),
                  isExpanded: true,
                  isDense: true,
                  value: selected,
                  items: [
                    for (final choice in choices.entries)
                      DropdownMenuItem(
                        value: choice.key,
                        child: Text(
                          choice.value.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                  ],
                  onChanged: interactionLocked
                      ? null
                      : (id) {
                          final source = choices[id];
                          if (source != null) _browse(source,registered:id?.startsWith('registered-')??false);
                        },
                ),
              ),
              if (_catalogCached)
                const Padding(
                  padding: EdgeInsets.only(left: 8),
                  child: Text('离线目录'),
                ),
            ],
          ),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(14, 4, 14, 6),
          child: Row(
            children: [
              Expanded(
                child: TextField(
                  key: const Key('public_shelf_search'),
                  controller: _catalogSearchController,
                  onChanged: (value) => setState(() => _catalogQuery = value),
                  decoration: const InputDecoration(
                    isDense: true,
                    hintText: '搜书',
                    prefixIcon: Icon(Icons.search, size: 18),
                  ),
                ),
              ),
              IconButton(
                key: const Key('public_shelf_more'),
                tooltip: '更多',
                onPressed: () =>
                    setState(() => _showCatalogMore = !_showCatalogMore),
                icon: Icon(
                  _showCatalogMore
                      ? Icons.expand_less
                      : Icons.filter_alt_outlined,
                ),
              ),
            ],
          ),
        ),
        if (_showCatalogMore)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 4),
            child: Wrap(
              spacing: 8,
              runSpacing: 4,
              children: [
                ShelfDisplayChoices(
                  listMode: ctrl.settings.shelfListMode,
                  onChanged: (value) => ctrl.updateSettings(
                    ctrl.settings.copyWith(shelfListMode: value),
                  ),
                ),
                TextButton.icon(
                  key: const Key('sync_now_button'),
                  onPressed: busy ? null : _refreshPublic,
                  icon: const Icon(Icons.refresh, size: 16),
                  label: const Text('刷新目录'),
                ),
                TextButton.icon(
                  key: const Key('source_settings_toggle'),
                  onPressed: interactionLocked ? null : _toggleSourceSettings,
                  icon: const Icon(Icons.tune, size: 16),
                  label: const Text('管理来源'),
                ),
              ],
            ),
          ),
        if (_catalogBusy) const LinearProgressIndicator(),
        if (_catalogError != null)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 4),
            child: Text(
              _catalogBooks.isEmpty ? '目录暂不可用，请稍后刷新' : '刷新失败，保留上次目录',
              style: TextStyle(color: palette.inkSecondary),
            ),
          ),
        Expanded(
          child: visible.isEmpty
              ? Center(
                  child: _catalogBusy
                      ? const Text('正在读取目录…')
                      : Text(
                          _catalogError != null
                              ? '目录加载失败'
                              : query.isEmpty
                              ? '目录暂无图书'
                              : '没有符合条件的图书',
                        ),
                )
              : ShelfBookLayout(
                  count: visible.length,
                  listMode: ctrl.settings.shelfListMode,
                  itemBuilder: (context, index) {
                    final book = visible[index],
                        installed = installedById[book.localId];
                    final summary = book.shelfSummary(
                      coverPath: installed?.coverPath,
                    );
                    final update =
                        installed != null &&
                        !_catalogCached &&
                        _updateStates.putIfAbsent(
                          '${book.localId}:${book.digest}:${installed.dirPath}',
                          () => CatalogService.needsUpdate(
                            Directory(installed.dirPath),
                            book,
                          ),
                        );
                    final fetching = _installing == book.localId;
                    final VoidCallback? action = fetching
                        ? null
                        : installed != null
                        ? () => _readCatalogBook(installed)
                        : busy || _catalogCached
                        ? null
                        : () => _installBook(book);
                    return ShelfBookCard(
                      book: summary,
                      einkMode: eink,
                      listMode: ctrl.settings.shelfListMode,
                      onOpen: action,
                      cover:
                          installed?.coverPath != null ||
                              eink ||
                              _catalogCached ||
                              book.coverUri == null
                          ? null
                          : _CatalogPreview(
                              key: ValueKey('${book.localId}:${book.digest}'),
                              book: book,
                              future: _previewFor(book),
                              summary: summary,
                            ),
                      actionLabel: fetching
                          ? '正在获取…'
                          : installed == null
                          ? '获取'
                          : '阅读',
                      onAction: action,
                      onUpdate: update && !busy
                          ? () => _installBook(book)
                          : null,
                    );
                  },
                ),
        ),
      ],
    );
  }

  Future<void> _syncNow() async {
    final source = _buildSourceFromForm();
    if (source.url.isEmpty) {
      _showToast('请先填写 Git 仓库或 ZIP 归档地址');
      return;
    }
    await widget.controller.saveRepo(source);
    if (!_isFixedOfficial(_catalogSource) && _catalogSource.id == source.id) {
      await _browse(source);
    }
    final result = await widget.controller.syncRepository(source);
    if (!mounted) return;
    if (result != null) {
      _showToast(
        '同步成功：新增 ${result.addedBooks.length} 本，更新 ${result.updatedBooks.length} 本',
      );
    }
  }

  Future<void> _saveOfficialCatalog() async {
    try {
      final uri = CatalogService.officialTransportUri(
        _officialCatalogController.text,
      );
      await widget.controller.updateSettings(
        widget.controller.settings.copyWith(officialCatalogUrl: uri?.toString() ?? ''),
      );
      if (!mounted) return;
      _showToast(uri == null ? '已恢复官方 GitHub 直连' : '官网优先，失败自动回退 GitHub');
      if (_isFixedOfficial(_catalogSource)) {
        // Refresh only the official directory, never download any book.
        await _refreshPublic();
      } else {
        await _refreshRegistered();
      }
    } catch (error) {
      if (mounted) _showToast(error.toString());
    }
  }

  Future<void> _saveSemanticServer() async {
    final url = _serverUrlController.text.trim();
    await widget.controller.updateSettings(
      widget.controller.settings.copyWith(semanticServerUrl: url),
    );
    _showToast(url.isEmpty ? '已清除远程语义检索地址' : '已保存远程语义检索地址');
  }

  Future<void> _testSemanticServer() async {
    final url = _serverUrlController.text.trim();
    if (url.isEmpty) {
      setState(() => _serverTestResult = '请先输入 OpenBook 服务器地址');
      return;
    }
    setState(() {
      _testingServer = true;
      _serverTestResult = null;
    });
    try {
      final msg = await widget.controller.testSemanticServer(url);
      if (!mounted) return;
      setState(() => _serverTestResult = msg);
    } catch (e) {
      if (!mounted) return;
      setState(() => _serverTestResult = '连接失败：$e');
    } finally {
      if (mounted) {
        setState(() => _testingServer = false);
      }
    }
  }

  void _showToast(String message) {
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
        final ctrl = widget.controller;
        final eink = ctrl.settings.einkMode;
        final palette = OpenBookPalette.resolve(context, einkMode: eink);
        final sources = ctrl.repos
            .where((repo) => !_isFixedOfficial(repo))
            .toList();
        final progress = ctrl.syncProgress;
        final lastResult = ctrl.lastSyncResult;

        return PopScope<void>(
          canPop: _installing == null,
          onPopInvokedWithResult: (didPop, _) {
            if (!didPop && _installing != null) _showToast('正在安全保存书籍，请稍候');
          },
          child: Scaffold(
            appBar: AppBar(
              leading: _showSourceSettings
                  ? IconButton(
                      key: const Key('source_settings_toggle'),
                      tooltip: '返回公共书架',
                      icon: const Icon(Icons.arrow_back),
                      onPressed: _toggleSourceSettings,
                    )
                  : null,
              title: Text(_showSourceSettings ? '书库来源' : '公共书库'),
              bottom: PreferredSize(
                preferredSize: const Size.fromHeight(1),
                child: Container(height: 1, color: palette.border),
              ),
            ),
            body: !_showSourceSettings
                ? _buildCatalogShelf(ctrl, palette, eink, sources)
                : ListView(
                    padding: const EdgeInsets.fromLTRB(16, 14, 16, 28),
                    children: <Widget>[
                      if (_showSourceSettings) ...<Widget>[
                        _SectionCard(
                          einkMode: eink,
                          title: '自定义来源',
                          trailing: TextButton.icon(
                            onPressed: _prepareNewRepo,
                            icon: const Icon(Icons.add, size: 17),
                            label: const Text('新增书库源'),
                          ),
                          child: Column(
                            children: sources.isEmpty
                                ? const [Text('暂无自定义来源')]
                                : sources.map((repo) {
                                    final selected = repo.id == _editingRepoId;
                                    return Padding(
                                      padding: const EdgeInsets.only(bottom: 8),
                                      child: Material(
                                        color: selected && !eink
                                            ? palette.surfaceMuted
                                            : palette.surface,
                                        shape: RoundedRectangleBorder(
                                          borderRadius: eink
                                              ? BorderRadius.zero
                                              : BorderRadius.circular(8),
                                          side: BorderSide(
                                            color: selected
                                                ? palette.accent
                                                : palette.border,
                                            width: selected ? 1.6 : 1,
                                          ),
                                        ),
                                        child: ListTile(
                                          dense: true,
                                          onTap: () => _loadRepoIntoForm(repo),
                                          title: Row(
                                            children: <Widget>[
                                              Expanded(
                                                child: Text(
                                                  repo.name,
                                                  style: TextStyle(
                                                    fontSize: 14,
                                                    fontWeight: FontWeight.w700,
                                                    color: palette.ink,
                                                  ),
                                                ),
                                              ),
                                              Container(
                                                padding:
                                                    const EdgeInsets.symmetric(
                                                      horizontal: 6,
                                                      vertical: 1.5,
                                                    ),
                                                decoration: BoxDecoration(
                                                  border: Border.all(
                                                    color: palette.border,
                                                  ),
                                                  borderRadius: eink
                                                      ? BorderRadius.zero
                                                      : BorderRadius.circular(
                                                          4,
                                                        ),
                                                ),
                                                child: Text(
                                                  repo.branch,
                                                  style: TextStyle(
                                                    fontSize: 11,
                                                    fontWeight: FontWeight.w600,
                                                    color: palette.ink,
                                                  ),
                                                ),
                                              ),
                                            ],
                                          ),
                                          subtitle: Column(
                                            crossAxisAlignment:
                                                CrossAxisAlignment.start,
                                            children: <Widget>[
                                              const SizedBox(height: 2),
                                              Text(
                                                repo.url,
                                                maxLines: 1,
                                                overflow: TextOverflow.ellipsis,
                                                style: TextStyle(
                                                  fontSize: 12,
                                                  color: palette.inkSecondary,
                                                ),
                                              ),
                                              if (repo.lastSyncedAt != null)
                                                Text(
                                                  '上次同步：${_formatTime(repo.lastSyncedAt!)} · ${repo.lastBookCount} 本',
                                                  style: TextStyle(
                                                    fontSize: 11,
                                                    color: palette.inkSecondary,
                                                  ),
                                                ),
                                            ],
                                          ),
                                          trailing: IconButton(
                                            key: Key('delete_repo_${repo.id}'),
                                            tooltip: '删除书库源（不删除书籍）',
                                            icon: Icon(
                                              Icons.delete_outline,
                                              size: 18,
                                              color: palette.inkSecondary,
                                            ),
                                            onPressed: ctrl.isSyncing
                                                ? null
                                                : () =>
                                                      _deleteSavedRepo(repo.id),
                                          ),
                                        ),
                                      ),
                                    );
                                  }).toList(),
                          ),
                        ),
                        const SizedBox(height: 14),
                        _SectionCard(
                          einkMode: eink,
                          title: '来源设置',
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: <Widget>[
                              TextField(
                                controller: _nameController,
                                decoration: const InputDecoration(
                                  labelText: '书库名称',
                                  hintText: '例如：我的社区书库',
                                ),
                              ),
                              const SizedBox(height: 10),
                              TextField(
                                key: const Key('git_repo_url_input'),
                                controller: _urlController,
                                onChanged: (_) => setState(() {}),
                                decoration: const InputDecoration(
                                  labelText: 'GitHub / Gitee / HTTPS 目录（或 ZIP）',
                                  hintText: GitRepoSource.defaultRepoUrl,
                                ),
                              ),
                              const SizedBox(height: 10),
                              Row(
                                children: <Widget>[
                                  Expanded(
                                    flex: 2,
                                    child: TextField(
                                      key: const Key('git_branch_input'),
                                      controller: _branchController,
                                      onChanged: (_) => setState(() {}),
                                      decoration: const InputDecoration(
                                        labelText: '分支',
                                        hintText: 'main',
                                      ),
                                    ),
                                  ),
                                  const SizedBox(width: 10),
                                  Expanded(
                                    flex: 3,
                                    child: TextField(
                                      controller: _tokenController,
                                      obscureText: _obscureToken,
                                      decoration: InputDecoration(
                                        labelText: 'ZIP Token（可选）',
                                        suffixIcon: IconButton(
                                          icon: Icon(
                                            _obscureToken
                                                ? Icons.visibility_outlined
                                                : Icons.visibility_off_outlined,
                                            size: 18,
                                          ),
                                          onPressed: () => setState(
                                            () =>
                                                _obscureToken = !_obscureToken,
                                          ),
                                        ),
                                      ),
                                    ),
                                  ),
                                ],
                              ),
                              const SizedBox(height: 10),
                              if (_showArchiveSettings)
                                Container(
                                  width: double.infinity,
                                  padding: const EdgeInsets.all(9),
                                  decoration: BoxDecoration(
                                    color: eink
                                        ? Colors.white
                                        : palette.surfaceMuted,
                                    border: Border.all(color: palette.border),
                                    borderRadius: eink
                                        ? BorderRadius.zero
                                        : BorderRadius.circular(8),
                                  ),
                                  child: Text(
                                    '归档解析：${_previewArchiveUrl()}',
                                    style: TextStyle(
                                      fontSize: 11.5,
                                      height: 1.4,
                                      color: palette.inkSecondary,
                                    ),
                                  ),
                                ),
                              const SizedBox(height: 12),
                              Row(
                                children: <Widget>[
                                  Expanded(
                                    child: OutlinedButton(
                                      onPressed: ctrl.isSyncing
                                          ? null
                                          : _saveCurrentRepo,
                                      child: const Text('保存配置'),
                                    ),
                                  ),
                                  const SizedBox(width: 10),
                                  Expanded(
                                    flex: 2,
                                    child: FilledButton.icon(
                                      key: const Key('custom_browse_button'),
                                      onPressed: ctrl.isSyncing || _catalogBusy
                                          ? null
                                          : () => _browse(
                                              _buildSourceFromForm(),
                                              save: true,
                                            ),
                                      icon: const Icon(Icons.sync, size: 18),
                                      label: Text(
                                        _catalogBusy ? '正在读取…' : '浏览自定义目录',
                                      ),
                                    ),
                                  ),
                                ],
                              ),
                              if (progress.stage != SyncStage.idle) ...<Widget>[
                                const SizedBox(height: 12),
                                Container(
                                  width: double.infinity,
                                  padding: const EdgeInsets.all(10),
                                  decoration: BoxDecoration(
                                    border: Border.all(color: palette.border),
                                    borderRadius: eink
                                        ? BorderRadius.zero
                                        : BorderRadius.circular(8),
                                  ),
                                  child: Column(
                                    crossAxisAlignment:
                                        CrossAxisAlignment.start,
                                    children: <Widget>[
                                      Text(
                                        progress.message,
                                        style: TextStyle(
                                          fontSize: 12.5,
                                          fontWeight: FontWeight.w600,
                                          color: palette.ink,
                                        ),
                                      ),
                                      if (ctrl.isSyncing) ...<Widget>[
                                        const SizedBox(height: 8),
                                        LinearProgressIndicator(
                                          value: progress.fraction,
                                          color: palette.accent,
                                          backgroundColor: palette.surfaceMuted,
                                        ),
                                      ],
                                      if (lastResult != null &&
                                          progress.stage ==
                                              SyncStage.done) ...<Widget>[
                                        const SizedBox(height: 6),
                                        Text(
                                          '书库共 ${lastResult.totalBooksInArchive} 本有效书籍（保留已有阅读进度）',
                                          style: TextStyle(
                                            fontSize: 12,
                                            color: palette.inkSecondary,
                                          ),
                                        ),
                                      ],
                                    ],
                                  ),
                                ),
                              ],
                              Align(
                                alignment: Alignment.centerRight,
                                child: TextButton(
                                  onPressed: ctrl.isSyncing || _catalogBusy
                                      ? null
                                      : () => setState(
                                          () => _showArchiveSettings =
                                              !_showArchiveSettings,
                                        ),
                                  child: Text(
                                    _showArchiveSettings
                                        ? '隐藏旧版 ZIP 选项'
                                        : '旧版 ZIP 选项',
                                  ),
                                ),
                              ),
                              if (_showArchiveSettings)
                                Align(
                                  alignment: Alignment.centerRight,
                                  child: TextButton(
                                    onPressed: ctrl.isSyncing || _catalogBusy
                                        ? null
                                        : _syncNow,
                                    child: const Text('旧版书库：整仓 ZIP 同步'),
                                  ),
                                ),
                            ],
                          ),
                        ),
                        const SizedBox(height: 14),
                        _SectionCard(
                          einkMode: eink,
                          title: '官方书库连接',
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              TextField(
                                key: const Key('official_catalog_url'),
                                controller: _officialCatalogController,
                                decoration: const InputDecoration(
                                  labelText: '官网目录 HTTPS 地址（可选）',
                                  hintText: 'https://example.org/catalog.json',
                                  helperText: '仅填写你信任的官方公版镜像或官网',
                                ),
                              ),
                              const SizedBox(height: 8),
                              OutlinedButton(
                                key: const Key('save_official_catalog'),
                                onPressed: _catalogBusy || ctrl.isSyncing
                                    ? null
                                    : _saveOfficialCatalog,
                                child: const Text('保存，失败自动回退 GitHub'),
                              ),
                            ],
                          ),
                        ),
                        const SizedBox(height: 12),
                        _SectionCard(
                          einkMode: eink,
                          title: '远程语义向量检索服务（可选）',
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: <Widget>[
                              Text(
                                '本地离线精确搜索（书名 / 作者 / ISBN / 正文）默认零网络可用。如需跨书概念语义检索，可填入局域网或云端 OpenBook Rust 服务地址。',
                                style: TextStyle(
                                  fontSize: 12.5,
                                  height: 1.45,
                                  color: palette.inkSecondary,
                                ),
                              ),
                              const SizedBox(height: 10),
                              TextField(
                                key: const Key('semantic_server_input'),
                                controller: _serverUrlController,
                                decoration: const InputDecoration(
                                  labelText: 'OpenBook 服务器地址',
                                  hintText: '例如：http://192.168.1.10:8787',
                                ),
                              ),
                              const SizedBox(height: 10),
                              Row(
                                children: <Widget>[
                                  Expanded(
                                    child: OutlinedButton(
                                      key: const Key(
                                        'test_semantic_server_button',
                                      ),
                                      onPressed: _testingServer
                                          ? null
                                          : _testSemanticServer,
                                      child: Text(
                                        _testingServer ? '测试中…' : '测试连接',
                                      ),
                                    ),
                                  ),
                                  const SizedBox(width: 10),
                                  Expanded(
                                    child: FilledButton(
                                      key: const Key(
                                        'save_semantic_server_button',
                                      ),
                                      onPressed: _saveSemanticServer,
                                      child: const Text('保存地址'),
                                    ),
                                  ),
                                ],
                              ),
                              if (_serverTestResult != null) ...<Widget>[
                                const SizedBox(height: 8),
                                Text(
                                  _serverTestResult!,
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
                      ],
                    ],
                  ),
          ),
        );
      },
    );
  }

  String _formatTime(DateTime dt) {
    final local = dt.toLocal();
    String pad(int n) => n.toString().padLeft(2, '0');
    return '${local.year}-${pad(local.month)}-${pad(local.day)} '
        '${pad(local.hour)}:${pad(local.minute)}';
  }
}

class _CatalogPreview extends StatelessWidget {
  const _CatalogPreview({
    super.key,
    required this.book,
    required this.future,
    required this.summary,
  });
  final CatalogBook book;
  final Future<Uint8List?> future;
  final BookSummary summary;
  @override
  Widget build(BuildContext context) {
    Widget fallback() => BookCoverWidget(book: summary, einkMode: false);
    return FutureBuilder<Uint8List?>(
      future: future,
      builder: (context, snapshot) {
        final bytes = snapshot.data;
        if (bytes == null) return fallback();
        return AspectRatio(
          aspectRatio: 8 / 11,
          child: ClipRRect(
            borderRadius: BorderRadius.circular(8),
            child: book.coverUri!.path.toLowerCase().endsWith('.svg')
                ? SvgPicture.memory(
                    bytes,
                    fit: BoxFit.cover,
                    placeholderBuilder: (_) => fallback(),
                    errorBuilder: (_, __, ___) => fallback(),
                  )
                : Image.memory(
                    bytes,
                    fit: BoxFit.cover,
                    cacheWidth: 400,
                    errorBuilder: (_, __, ___) => fallback(),
                  ),
          ),
        );
      },
    );
  }
}

class _SectionCard extends StatelessWidget {
  const _SectionCard({
    required this.einkMode,
    required this.title,
    required this.child,
    this.trailing,
  });

  final bool einkMode;
  final String title;
  final Widget child;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) {
    final palette = OpenBookPalette.resolve(context, einkMode: einkMode);
    return Container(
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: palette.surface,
        borderRadius: einkMode ? BorderRadius.zero : BorderRadius.circular(12),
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
                    fontSize: 15,
                    fontWeight: FontWeight.w700,
                    color: palette.ink,
                  ),
                ),
              ),
              ?trailing,
            ],
          ),
          const SizedBox(height: 10),
          child,
        ],
      ),
    );
  }
}

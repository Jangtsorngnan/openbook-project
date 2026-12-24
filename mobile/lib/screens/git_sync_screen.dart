import 'package:flutter/material.dart';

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

  String _editingRepoId = '';
  bool _obscureToken = true;
  String? _serverTestResult;
  bool _testingServer = false;
  bool _catalogBusy = false;
  bool _showSourceSettings = false;
  bool _showArchiveSettings = false;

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
    final active = _firstCustomRepo;
    _editingRepoId = active?.id ?? '';
    _nameController = TextEditingController(text: active?.name ?? '自定义 Git 书库');
    _urlController = TextEditingController(text: active?.url ?? '');
    _branchController = TextEditingController(text: active?.branch ?? 'main');
    _tokenController = TextEditingController(text: active?.token ?? '');
    _serverUrlController = TextEditingController(
      text: widget.controller.settings.semanticServerUrl,
    );
  }

  @override
  void dispose() {
    _nameController.dispose();
    _urlController.dispose();
    _branchController.dispose();
    _tokenController.dispose();
    _serverUrlController.dispose();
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
    _showToast('已保存书库源「${source.name}」');
  }

  Future<void> _browse(GitRepoSource source, {bool save = false}) async {
    if (source.url.isEmpty) {
      _showToast('请先填写书库地址');
      return;
    }
    final controller = widget.controller;
    setState(() => _catalogBusy = true);
    try {
      if (save) {
        // Validate the directory URL before saving the source.
        CatalogService.catalogUri(source);
        await controller.saveRepo(source);
        _editingRepoId = source.id;
      }
      var cached = false;
      final books = await widget.catalogService.load(
        source,
        cacheDir: controller.storage.catalogCacheDir,
        onCached: () => cached = true,
      );
      if (!mounted) return;
      if (books.isEmpty) {
        _showToast(cached ? '离线目录暂无书籍' : '这个目录暂时没有书');
        return;
      }
      final installed = controller.books.map((book) => book.id).toSet();
      var visible = books;
      final choice = await showModalBottomSheet<CatalogBook>(
        context: context,
        builder: (sheet) => StatefulBuilder(
          builder: (context, redraw) => SafeArea(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                ListTile(
                  title: Text(cached ? '${source.name} · 离线目录' : source.name),
                  subtitle: books.length < 8
                      ? const Text('选择一本下载到本地')
                      : TextField(
                          decoration: const InputDecoration(
                            hintText: '在当前目录查找书名',
                          ),
                          onChanged: (text) {
                            redraw(
                              () => visible = books
                                  .where(
                                    (book) => book.title.toLowerCase().contains(
                                      text.trim().toLowerCase(),
                                    ),
                                  )
                                  .toList(),
                            );
                          },
                        ),
                ),
                Flexible(
                  child: ListView.builder(
                    shrinkWrap: true,
                    itemCount: visible.length,
                    itemBuilder: (ctx, i) {
                      final book = visible[i];
                      return ListTile(
                        title: Text(book.title),
                        subtitle: book.languages.isEmpty
                            ? null
                            : Text(book.languages),
                        trailing: Icon(
                          installed.contains(book.localId)
                              ? Icons.refresh
                              : Icons.download_outlined,
                        ),
                        onTap: () => Navigator.pop(sheet, book),
                      );
                    },
                  ),
                ),
              ],
            ),
          ),
        ),
      );
      if (choice == null || !mounted) return;
      if (cached && installed.contains(choice.localId)) {
        _showToast('已下载，可返回私人书架阅读');
        return;
      }
      await widget.catalogService.install(
        choice,
        booksDir: controller.storage.booksDir,
      );
      await controller.reloadBooks();
      if (mounted) _showToast('《${choice.title}》已可离线阅读');
    } catch (e) {
      if (mounted) _showToast(e.toString());
    } finally {
      if (mounted) setState(() => _catalogBusy = false);
    }
  }

  Future<void> _syncNow() async {
    final source = _buildSourceFromForm();
    if (source.url.isEmpty) {
      _showToast('请先填写 Git 仓库或 ZIP 归档地址');
      return;
    }
    await widget.controller.saveRepo(source);
    final result = await widget.controller.syncRepository(source);
    if (!mounted) return;
    if (result != null) {
      _showToast(
        '同步成功：新增 ${result.addedBooks.length} 本，更新 ${result.updatedBooks.length} 本',
      );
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

        return Scaffold(
          appBar: AppBar(
            title: const Text('公共书库'),
            bottom: PreferredSize(
              preferredSize: const Size.fromHeight(1),
              child: Container(height: 1, color: palette.border),
            ),
          ),
          body: ListView(
            padding: const EdgeInsets.fromLTRB(16, 14, 16, 28),
            children: <Widget>[
              _SectionCard(
                einkMode: eink,
                title: GitRepoSource.defaultRepoName,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    const Text('GitHub · 按需下载到私人书架'),
                    const SizedBox(height: 10),
                    FilledButton.icon(
                      key: const Key('sync_now_button'),
                      onPressed: ctrl.isSyncing || _catalogBusy
                          ? null
                          : () => _browse(GitRepoSource.defaultPreset()),
                      icon: const Icon(Icons.menu_book_outlined, size: 18),
                      label: Text(_catalogBusy ? '正在读取…' : '浏览书库目录'),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 10),
              TextButton.icon(
                key: const Key('source_settings_toggle'),
                onPressed: ctrl.isSyncing || _catalogBusy
                    ? null
                    : () => setState(
                        () => _showSourceSettings = !_showSourceSettings,
                      ),
                icon: Icon(
                  _showSourceSettings ? Icons.expand_less : Icons.expand_more,
                ),
                label: const Text('其他书库与服务'),
              ),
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
                                        padding: const EdgeInsets.symmetric(
                                          horizontal: 6,
                                          vertical: 1.5,
                                        ),
                                        decoration: BoxDecoration(
                                          border: Border.all(
                                            color: palette.border,
                                          ),
                                          borderRadius: eink
                                              ? BorderRadius.zero
                                              : BorderRadius.circular(4),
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
                                        : () => _deleteSavedRepo(repo.id),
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
                                    () => _obscureToken = !_obscureToken,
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
                            color: eink ? Colors.white : palette.surfaceMuted,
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
                              label: Text(_catalogBusy ? '正在读取…' : '浏览自定义目录'),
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
                            crossAxisAlignment: CrossAxisAlignment.start,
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
                                  progress.stage == SyncStage.done) ...<Widget>[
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
                            _showArchiveSettings ? '隐藏旧版 ZIP 选项' : '旧版 ZIP 选项',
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
                              key: const Key('test_semantic_server_button'),
                              onPressed: _testingServer
                                  ? null
                                  : _testSemanticServer,
                              child: Text(_testingServer ? '测试中…' : '测试连接'),
                            ),
                          ),
                          const SizedBox(width: 10),
                          Expanded(
                            child: FilledButton(
                              key: const Key('save_semantic_server_button'),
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

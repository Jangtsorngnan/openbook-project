import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:http/http.dart' as http;

import '../data/local_storage.dart';
import '../data/openbook_parser.dart';
import '../models/ai_config.dart';
import '../models/book_models.dart';
import '../models/reader_models.dart';
import '../services/git_sync_service.dart';
import '../services/search_service.dart';

/// 全局应用状态控制器：管理本地书库、阅读偏好、软件墨水屏、10 类标签筛选、双模搜索、Git 同步与本机 BYOK AI 配置。
class AppController extends ChangeNotifier {
  AppController({
    required this.storage,
    this.parser = const OpenBookParser(),
    this.gitSyncService = const GitSyncService(),
    this.searchService = const SearchService(),
    this.aiConfigStorage = const AiConfigStorage(),
  });

  final LocalStorage storage;
  final OpenBookParser parser;
  final GitSyncService gitSyncService;
  final SearchService searchService;
  final AiConfigStorage aiConfigStorage;

  bool _initialized = false;
  bool _isLoading = true;
  List<BookSummary> _books = const <BookSummary>[];
  AppSettings _settings = const AppSettings();
  AiConfig _aiConfig = const AiConfig();
  Map<String, ReadingProgress> _progressMap = <String, ReadingProgress>{};
  Map<String, String> _favorites = {};
  List<GitRepoSource> _repos = <GitRepoSource>[];
  String _activeRepoId = '';

  final Set<String> _selectedTags = <String>{};
  String? _selectedLanguage;
  SearchMode _searchMode = SearchMode.exact;
  ExactSearchField _exactField = ExactSearchField.metadata;
  String _searchQuery = '';
  List<ExactSearchHit> _exactHits = const <ExactSearchHit>[];
  List<SemanticSearchHit> _semanticHits = const <SemanticSearchHit>[];
  bool _isSearching = false;
  String? _searchError;

  SyncProgress _syncProgress = const SyncProgress.idle();
  SyncResult? _lastSyncResult;
  String? _syncError;

  bool get initialized => _initialized;
  bool get isLoading => _isLoading;
  List<BookSummary> get books => _books;
  AppSettings get settings => _settings;
  AiConfig get aiConfig => _aiConfig;
  Map<String, ReadingProgress> get progressMap => _progressMap;
  List<GitRepoSource> get repos => _repos;
  Map<String, String> get favorites => Map.unmodifiable(_favorites);
  bool isFavorite(String id) => _favorites.containsKey(id);

  Future<void> toggleFavorite(String id, String title) async {
    final previous = _favorites;
    final next = Map<String, String>.of(previous);
    if (next.remove(id) == null) next[id] = title;
    _favorites = next;
    try {
      await storage.saveFavorites(next);
    } catch (_) {
      if (identical(_favorites, next)) _favorites = previous;
      rethrow;
    } finally {
      notifyListeners();
    }
  }

  Set<String> get selectedTags => Set<String>.unmodifiable(_selectedTags);
  String? get selectedLanguage => _selectedLanguage;
  List<String> get availableLanguages =>
      _books.expand((book) => book.readableLanguages).toSet().toList()..sort();
  List<BookSummary> get _languageBooks => _selectedLanguage == null
      ? _books
      : _books
            .where((book) => book.readableLanguages.contains(_selectedLanguage))
            .toList();
  SearchMode get searchMode => _searchMode;
  ExactSearchField get exactField => _exactField;
  String get searchQuery => _searchQuery;
  List<ExactSearchHit> get exactHits => _exactHits;
  List<SemanticSearchHit> get semanticHits => _semanticHits;
  bool get isSearching => _isSearching;
  String? get searchError => _searchError;
  SyncProgress get syncProgress => _syncProgress;
  SyncResult? get lastSyncResult => _lastSyncResult;
  String? get syncError => _syncError;

  bool get isSyncing =>
      _syncProgress.stage == SyncStage.downloading ||
      _syncProgress.stage == SyncStage.extracting ||
      _syncProgress.stage == SyncStage.applying;

  GitRepoSource? get activeRepo {
    for (final repo in _repos) {
      if (repo.id == _activeRepoId) return repo;
    }
    return _repos.firstOrNull;
  }

  Map<String, int> get presetTagCounts => SearchService.countPresetTags(_books);

  List<BookSummary> get filteredBooks =>
      SearchService.filterByTags(_languageBooks, _selectedTags);

  ReadingProgress? progressFor(String bookId) => _progressMap[bookId];

  Future<void> initialize({AssetBundle? bundle}) async {
    _isLoading = true;
    notifyListeners();

    await storage.seedDemoBookIfNeeded(bundle: bundle);
    _settings = await storage.loadSettings();
    _aiConfig = await aiConfigStorage.load();
    _progressMap = await storage.loadAllProgress();
    _favorites = storage.loadFavorites();
    _repos = await storage.loadRepos();
    _activeRepoId = _repos.firstOrNull?.id ?? '';
    _books = await storage.listBooks();
    _initialized = true;
    _isLoading = false;
    notifyListeners();
  }

  Future<void> reloadBooks() async {
    _books = await storage.listBooks();
    if (!availableLanguages.contains(_selectedLanguage))
      _selectedLanguage = null;
    if (_searchQuery.trim().isNotEmpty && _searchMode == SearchMode.exact) {
      _runExactSearchNow();
    }
    notifyListeners();
  }

  Future<void> updateSettings(AppSettings next) async {
    _settings = next;
    notifyListeners();
    await storage.saveSettings(_settings);
  }

  Future<void> updateAiConfig(AiConfig next) async {
    _aiConfig = next;
    notifyListeners();
    await aiConfigStorage.save(_aiConfig);
  }

  Future<void> setAiEnabled(bool enabled) async {
    await updateAiConfig(
      _aiConfig.copyWith(
        enabled: enabled,
        apiKey: enabled ? _aiConfig.apiKey : '',
        externalSearchApiKey: enabled ? _aiConfig.externalSearchApiKey : '',
      ),
    );
  }

  /// 一键切换软件墨水屏模式；首次开启默认启用点击分页阅读。
  Future<void> toggleEinkMode() async {
    final enabling = !_settings.einkMode;
    await updateSettings(
      _settings.copyWith(
        einkMode: enabling,
        einkPaginated: enabling ? true : _settings.einkPaginated,
      ),
    );
  }

  Future<void> saveReadingProgress(
    ReadingProgress progress, {
    bool notify = true,
  }) async {
    _progressMap[progress.bookId] = progress;
    if (notify) notifyListeners();
    await storage.saveProgress(progress);
  }

  Future<BookSummary> updateBookMetadata({
    required BookSummary book,
    required String author,
    required String isbn,
    required List<String> tags,
  }) async {
    final updated = await storage.updateBookMetadata(
      bookDirPath: book.dirPath,
      downloadedBook: book.catalogSource == null ? null : book,
      author: author,
      isbn: isbn,
      tags: tags,
    );
    _books = _books.map((b) => b.id == updated.id ? updated : b).toList();
    if (_searchQuery.trim().isNotEmpty && _searchMode == SearchMode.exact) {
      _runExactSearchNow();
    }
    notifyListeners();
    return updated;
  }

  void toggleTag(String tag) {
    if (_selectedTags.contains(tag)) {
      _selectedTags.remove(tag);
    } else {
      _selectedTags.add(tag);
    }
    if (_searchQuery.trim().isNotEmpty && _searchMode == SearchMode.exact) {
      _runExactSearchNow();
    }
    notifyListeners();
  }

  void clearTags() {
    if (_selectedTags.isEmpty) return;
    _selectedTags.clear();
    if (_searchQuery.trim().isNotEmpty && _searchMode == SearchMode.exact) {
      _runExactSearchNow();
    }
    notifyListeners();
  }

  void setLanguage(String? language) {
    if (language != null && !availableLanguages.contains(language)) return;
    if (_selectedLanguage == language) return;
    _selectedLanguage = language;
    if (_searchQuery.trim().isNotEmpty && _searchMode == SearchMode.exact) {
      _runExactSearchNow();
    }
    notifyListeners();
  }

  void setSearchMode(SearchMode mode) {
    if (_searchMode == mode) return;
    _searchMode = mode;
    if (mode == SearchMode.semantic) _selectedLanguage = null;
    _searchError = null;
    if (_searchQuery.trim().isNotEmpty) {
      if (mode == SearchMode.exact) {
        _runExactSearchNow();
      } else {
        runSemanticSearch();
      }
    }
    notifyListeners();
  }

  void setExactField(ExactSearchField field) {
    if (_exactField == field) return;
    _exactField = field;
    if (_searchQuery.trim().isNotEmpty && _searchMode == SearchMode.exact) {
      _runExactSearchNow();
    }
    notifyListeners();
  }

  void setSearchQuery(String query) {
    _searchQuery = query;
    _searchError = null;
    if (query.trim().isEmpty) {
      _exactHits = const <ExactSearchHit>[];
      _semanticHits = const <SemanticSearchHit>[];
      notifyListeners();
      return;
    }
    if (_searchMode == SearchMode.exact) {
      _runExactSearchNow();
      notifyListeners();
    } else {
      notifyListeners();
    }
  }

  void clearSearch() {
    _searchQuery = '';
    _exactHits = const <ExactSearchHit>[];
    _semanticHits = const <SemanticSearchHit>[];
    _searchError = null;
    _isSearching = false;
    notifyListeners();
  }

  void _runExactSearchNow() {
    _exactHits = searchService.searchExact(
      books: _languageBooks,
      query: _searchQuery,
      field: _exactField,
      selectedTags: _selectedTags,
    );
  }

  Future<void> runSemanticSearch({http.Client? client}) async {
    final trimmed = _searchQuery.trim();
    if (trimmed.isEmpty) {
      _semanticHits = const <SemanticSearchHit>[];
      _searchError = null;
      notifyListeners();
      return;
    }
    if (!_settings.hasSemanticServer) {
      _semanticHits = const <SemanticSearchHit>[];
      _searchError = '请先在「Git 书库与服务」页配置 OpenBook 服务器地址以启用语义向量检索';
      notifyListeners();
      return;
    }

    _isSearching = true;
    _searchError = null;
    notifyListeners();

    try {
      _semanticHits = await searchService.searchSemanticRemote(
        serverBaseUrl: _settings.semanticServerUrl,
        query: trimmed,
        selectedTags: _selectedTags,
        localBooks: _books,
        client: client,
      );
    } catch (e) {
      _semanticHits = const <SemanticSearchHit>[];
      _searchError = '语义检索失败：$e';
    } finally {
      _isSearching = false;
      notifyListeners();
    }
  }

  void selectRepo(String repoId) {
    _activeRepoId = repoId;
    notifyListeners();
  }

  Future<void> saveRepo(GitRepoSource repo) async {
    final idx = _repos.indexWhere((r) => r.id == repo.id);
    if (idx >= 0) {
      _repos = List<GitRepoSource>.from(_repos)..[idx] = repo;
    } else {
      _repos = <GitRepoSource>[..._repos, repo];
    }
    _activeRepoId = repo.id;
    await storage.saveRepos(_repos);
    notifyListeners();
  }

  Future<void> deleteRepo(String repoId) async {
    if (isSyncing) return;
    final remaining = _repos.where((r) => r.id != repoId).toList();
    if (remaining.length == _repos.length) return;
    await storage.saveRepos(remaining);
    _repos = remaining;
    if (_activeRepoId == repoId || _repos.isEmpty) {
      _activeRepoId = _repos.firstOrNull?.id ?? '';
    }
    notifyListeners();
  }

  Future<SyncResult?> syncRepository(
    GitRepoSource source, {
    http.Client? client,
  }) async {
    if (isSyncing) return null;
    _syncError = null;
    _lastSyncResult = null;
    _syncProgress = const SyncProgress(
      stage: SyncStage.downloading,
      message: '准备拉取远程 Git 书库…',
    );
    notifyListeners();

    try {
      final result = await gitSyncService.syncRepository(
        source,
        booksDir: storage.booksDir,
        client: client,
        onProgress: (progress) {
          _syncProgress = progress;
          notifyListeners();
        },
      );

      final updatedSource = source.copyWith(
        lastSyncedAt: result.syncedAt,
        lastBookCount: result.totalBooksInArchive,
      );
      await saveRepo(updatedSource);
      _books = await storage.listBooks();
      if (!availableLanguages.contains(_selectedLanguage))
        _selectedLanguage = null;
      _lastSyncResult = result;
      if (_searchQuery.trim().isNotEmpty && _searchMode == SearchMode.exact) {
        _runExactSearchNow();
      }
      notifyListeners();
      return result;
    } catch (e) {
      _syncError = e.toString();
      _syncProgress = SyncProgress(
        stage: SyncStage.error,
        message: _syncError!,
      );
      notifyListeners();
      return null;
    }
  }

  Future<String> testSemanticServer(String serverUrl, {http.Client? client}) {
    return searchService.testRemoteServer(serverUrl, client: client);
  }
}

import 'book_models.dart';

enum ReadingMode { translation, original, bilingual }

enum SearchMode { exact, semantic }

enum ExactSearchField { metadata, all, title, author, isbn, tag, content }

class ReadingProgress {
  const ReadingProgress({
    required this.bookId,
    required this.chapterId,
    this.edition = '',
    this.pageIndex = 0,
    this.scrollOffset = 0.0,
    this.blockId,
    required this.updatedAt,
  });

  final String bookId;
  final String chapterId;
  final String edition;
  final int pageIndex;
  final double scrollOffset;
  final String? blockId;
  final DateTime updatedAt;

  ReadingProgress copyWith({
    String? chapterId,
    String? edition,
    int? pageIndex,
    double? scrollOffset,
    String? blockId,
    DateTime? updatedAt,
  }) {
    return ReadingProgress(
      bookId: bookId,
      chapterId: chapterId ?? this.chapterId,
      edition: edition ?? this.edition,
      pageIndex: pageIndex ?? this.pageIndex,
      scrollOffset: scrollOffset ?? this.scrollOffset,
      blockId: blockId ?? this.blockId,
      updatedAt: updatedAt ?? this.updatedAt,
    );
  }

  Map<String, dynamic> toJson() => <String, dynamic>{
    'bookId': bookId,
    'chapterId': chapterId,
    'edition': edition,
    'pageIndex': pageIndex,
    'scrollOffset': scrollOffset,
    'blockId': blockId,
    'updatedAt': updatedAt.toIso8601String(),
  };

  factory ReadingProgress.fromJson(Map<String, dynamic> json) {
    return ReadingProgress(
      bookId: (json['bookId'] ?? '').toString(),
      chapterId: (json['chapterId'] ?? '').toString(),
      edition: (json['edition'] ?? '').toString(),
      pageIndex: (json['pageIndex'] as num?)?.toInt() ?? 0,
      scrollOffset: (json['scrollOffset'] as num?)?.toDouble() ?? 0.0,
      blockId: json['blockId']?.toString(),
      updatedAt:
          DateTime.tryParse((json['updatedAt'] ?? '').toString()) ??
          DateTime.fromMillisecondsSinceEpoch(0),
    );
  }
}

class AppSettings {
  const AppSettings({
    this.fontSize = 18.0,
    this.lineHeight = 1.65,
    this.readingMode = ReadingMode.translation,
    this.einkMode = false,
    this.darkThemeEnabled = false,
    this.advancedReadingOpen = false,
    this.referenceEnabled = false,
    this.einkPaginated = true,
    this.volumeKeysEnabled = false,
    this.einkFullRefreshEvery = 0,
    this.semanticServerUrl = '',
    this.officialCatalogUrl = '',
    this.shelfListMode = false,
  });

  final double fontSize;
  final double lineHeight;
  final ReadingMode readingMode;
  final bool einkMode;
  final bool darkThemeEnabled;
  final bool advancedReadingOpen;
  final bool referenceEnabled;
  final bool einkPaginated;
  final bool volumeKeysEnabled;
  final int einkFullRefreshEvery;
  final String semanticServerUrl;
  final String officialCatalogUrl;
  final bool shelfListMode;

  bool get hasSemanticServer => semanticServerUrl.trim().isNotEmpty;

  AppSettings copyWith({
    double? fontSize,
    double? lineHeight,
    ReadingMode? readingMode,
    bool? einkMode,
    bool? darkThemeEnabled,
    bool? advancedReadingOpen,
    bool? referenceEnabled,
    bool? einkPaginated,
    bool? volumeKeysEnabled,
    int? einkFullRefreshEvery,
    String? semanticServerUrl,
    String? officialCatalogUrl,
    bool? shelfListMode,
  }) {
    return AppSettings(
      fontSize: fontSize ?? this.fontSize,
      lineHeight: lineHeight ?? this.lineHeight,
      readingMode: readingMode ?? this.readingMode,
      einkMode: einkMode ?? this.einkMode,
      darkThemeEnabled: darkThemeEnabled ?? this.darkThemeEnabled,
      advancedReadingOpen: advancedReadingOpen ?? this.advancedReadingOpen,
      referenceEnabled: referenceEnabled ?? this.referenceEnabled,
      einkPaginated: einkPaginated ?? this.einkPaginated,
      volumeKeysEnabled: volumeKeysEnabled ?? this.volumeKeysEnabled,
      einkFullRefreshEvery: einkFullRefreshEvery ?? this.einkFullRefreshEvery,
      semanticServerUrl: semanticServerUrl ?? this.semanticServerUrl,
      officialCatalogUrl: officialCatalogUrl ?? this.officialCatalogUrl,
      shelfListMode: shelfListMode ?? this.shelfListMode,
    );
  }

  Map<String, dynamic> toJson() => <String, dynamic>{
    'fontSize': fontSize,
    'lineHeight': lineHeight,
    'readingMode': readingMode.name,
    'einkMode': einkMode,
    'darkThemeEnabled': darkThemeEnabled,
    'advancedReadingOpen': advancedReadingOpen,
    'referenceEnabled': referenceEnabled,
    'einkPaginated': einkPaginated,
    'volumeKeysEnabled': volumeKeysEnabled,
    'einkFullRefreshEvery': einkFullRefreshEvery,
    'semanticServerUrl': semanticServerUrl,
    'officialCatalogUrl': officialCatalogUrl,
    'shelfListMode': shelfListMode,
  };

  factory AppSettings.fromJson(Map<String, dynamic> json) {
    final modeName = (json['readingMode'] ?? 'translation').toString();
    final mode = ReadingMode.values.firstWhere(
      (m) => m.name == modeName,
      orElse: () => ReadingMode.translation,
    );
    return AppSettings(
      fontSize: ((json['fontSize'] as num?)?.toDouble() ?? 18.0).clamp(
        13.0,
        30.0,
      ),
      lineHeight: ((json['lineHeight'] as num?)?.toDouble() ?? 1.65).clamp(
        1.2,
        2.4,
      ),
      readingMode: mode,
      einkMode: json['einkMode'] == true,
      darkThemeEnabled: json['darkThemeEnabled'] == true,
      advancedReadingOpen: json['advancedReadingOpen'] == true,
      referenceEnabled: json['referenceEnabled'] == true,
      einkPaginated: json['einkPaginated'] != false,
      volumeKeysEnabled: json['volumeKeysEnabled'] == true,
      einkFullRefreshEvery:
          (json['einkFullRefreshEvery'] as num?)?.toInt() ?? 0,
      semanticServerUrl: (json['semanticServerUrl'] ?? '').toString().trim(),
      officialCatalogUrl: (json['officialCatalogUrl'] ?? '').toString().trim(),
      shelfListMode: json['shelfListMode'] == true,
    );
  }
}

class GitRepoSource {
  const GitRepoSource({
    required this.id,
    required this.name,
    required this.url,
    this.branch = 'main',
    this.token = '',
    this.lastSyncedAt,
    this.lastBookCount = 0,
  });

  static const String defaultRepoId = 'default-openbook-public-library';
  static const String defaultRepoName = 'OpenBook 公开示例书库';
  static const String defaultRepoUrl =
      'https://github.com/Jangtsorngnan/openbook-public-library';

  static const String _legacyRepoId = 'default-openbook-library';
  static const String _legacyRepoName = 'OpenBook 官方书库';
  static const String _legacyRepoUrl =
      'https://github.com/Jangtsorngnan/openbook-library';

  static GitRepoSource defaultPreset() => const GitRepoSource(
    id: defaultRepoId,
    name: defaultRepoName,
    url: defaultRepoUrl,
    branch: 'main',
  );

  bool get _isUntouchedLegacyDefault =>
      id == _legacyRepoId &&
      name == _legacyRepoName &&
      url == _legacyRepoUrl &&
      branch == 'main' &&
      token.isEmpty &&
      lastSyncedAt == null &&
      lastBookCount == 0;

  bool get _isPublicPreset =>
      (id == defaultRepoId || id.startsWith('$defaultRepoId-')) &&
      url == defaultRepoUrl &&
      branch == 'main';

  /// Add the token-free public preset without changing any used/custom source.
  /// Return the original list when no migration is needed (avoid rewriting).
  static List<GitRepoSource> migrateSavedSources(List<GitRepoSource> saved) {
    var hasPublic = saved.any((repo) => repo._isPublicPreset);
    final usedIds = saved.map((repo) => repo.id).toSet();
    GitRepoSource newPreset() {
      var id = defaultRepoId;
      var suffix = 2;
      while (usedIds.contains(id)) {
        id = '$defaultRepoId-$suffix';
        suffix++;
      }
      return defaultPreset().copyWith(id: id);
    }

    final result = <GitRepoSource>[];
    var changed = false;
    for (final repo in saved) {
      if (repo._isUntouchedLegacyDefault) {
        // An unused, unchanged default can be replaced in-place. Never carry
        // over an existing source's token or sync state to the public preset.
        changed = true;
        if (!hasPublic) {
          result.add(newPreset());
          hasPublic = true;
        }
      } else {
        result.add(repo);
      }
    }
    if (!hasPublic) {
      result.add(newPreset());
      changed = true;
    }
    return changed ? result : saved;
  }

  final String id;
  final String name;
  final String url;
  final String branch;
  final String token;
  final DateTime? lastSyncedAt;
  final int lastBookCount;

  GitRepoSource copyWith({
    String? id,
    String? name,
    String? url,
    String? branch,
    String? token,
    DateTime? lastSyncedAt,
    int? lastBookCount,
  }) {
    return GitRepoSource(
      id: id ?? this.id,
      name: name ?? this.name,
      url: url ?? this.url,
      branch: branch ?? this.branch,
      token: token ?? this.token,
      lastSyncedAt: lastSyncedAt ?? this.lastSyncedAt,
      lastBookCount: lastBookCount ?? this.lastBookCount,
    );
  }

  Map<String, dynamic> toJson() => <String, dynamic>{
    'id': id,
    'name': name,
    'url': url,
    'branch': branch,
    'token': token,
    'lastSyncedAt': lastSyncedAt?.toIso8601String(),
    'lastBookCount': lastBookCount,
  };

  factory GitRepoSource.fromJson(Map<String, dynamic> json) {
    return GitRepoSource(
      id: (json['id'] ?? '').toString(),
      name: (json['name'] ?? '').toString(),
      url: (json['url'] ?? '').toString(),
      branch: (json['branch'] ?? 'main').toString().trim().isEmpty
          ? 'main'
          : (json['branch'] ?? 'main').toString().trim(),
      token: (json['token'] ?? '').toString(),
      lastSyncedAt: json['lastSyncedAt'] == null
          ? null
          : DateTime.tryParse(json['lastSyncedAt'].toString()),
      lastBookCount: (json['lastBookCount'] as num?)?.toInt() ?? 0,
    );
  }
}

enum SyncStage { idle, downloading, extracting, applying, done, error }

class SyncProgress {
  const SyncProgress({
    required this.stage,
    required this.message,
    this.receivedBytes = 0,
    this.totalBytes = 0,
    this.fraction,
  });

  const SyncProgress.idle()
    : stage = SyncStage.idle,
      message = '',
      receivedBytes = 0,
      totalBytes = 0,
      fraction = null;

  final SyncStage stage;
  final String message;
  final int receivedBytes;
  final int totalBytes;
  final double? fraction;
}

class SyncResult {
  const SyncResult({
    required this.repoName,
    required this.repoUrl,
    required this.branch,
    required this.addedBooks,
    required this.updatedBooks,
    required this.totalBooksInArchive,
    required this.syncedAt,
  });

  final String repoName;
  final String repoUrl;
  final String branch;
  final List<String> addedBooks;
  final List<String> updatedBooks;
  final int totalBooksInArchive;
  final DateTime syncedAt;
}

class ExactSearchHit {
  const ExactSearchHit({
    required this.book,
    required this.matchedFields,
    this.chapterId,
    this.chapterTitle,
    this.blockId,
    this.snippet,
    required this.query,
    required this.priority,
  });

  final BookSummary book;
  final Set<ExactSearchField> matchedFields;
  final String? chapterId;
  final String? chapterTitle;
  final String? blockId;
  final String? snippet;
  final String query;
  final int priority;
}

class SemanticSearchHit {
  const SemanticSearchHit({
    required this.bookKey,
    required this.bookTitle,
    this.author = '',
    this.tags = const <String>[],
    this.chapterId,
    this.chapterTitle,
    this.blockId,
    required this.snippet,
    required this.score,
    this.localBook,
  });

  final String bookKey;
  final String bookTitle;
  final String author;
  final List<String> tags;
  final String? chapterId;
  final String? chapterTitle;
  final String? blockId;
  final String snippet;
  final double score;
  final BookSummary? localBook;

  int get percentScore => (score * 100).round().clamp(0, 100);
}

import 'dart:convert';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';

import '../models/book_models.dart';
import '../models/reader_models.dart';
import '../services/catalog_service.dart';
import 'openbook_parser.dart';

/// 管理 OpenBook 本地文档目录：内置示例书展开、书目扫描、元数据原子写回、设置与阅读进度持久化。
class LocalStorage {
  LocalStorage({
    required this.rootDir,
    this.parser = const OpenBookParser(),
    this.replaceFileForTesting,
  });

  final Directory rootDir;
  final OpenBookParser parser;
  // Fault injection is used only by storage tests; recovery always uses the
  // real filesystem rename, even when replacement fails.
  final void Function(File temporary, File target)? replaceFileForTesting;
  final Set<String> _recoveredPaths = <String>{};

  bool _restoredCatalogCopies = false;

  Directory get booksDir => Directory(p.join(rootDir.path, 'books'));
  Directory get stateDir => Directory(p.join(rootDir.path, 'state'));
  Directory get catalogCacheDir =>
      Directory(p.join(stateDir.path, 'catalog-cache'));
  File get settingsFile => File(p.join(stateDir.path, 'settings.json'));
  File get progressFile => File(p.join(stateDir.path, 'progress.json'));
  File get reposFile => File(p.join(stateDir.path, 'repos.json'));
  File get _favoritesFile => File(p.join(stateDir.path, 'favorites.json'));
  File _downloadMetadata(String bookId) =>
      File(p.join(stateDir.path, 'download-metadata', '$bookId.json'));

  Map<String, String> loadFavorites() {
    _recoverAtomicFile(_favoritesFile);
    try {
      if (!_favoritesFile.existsSync()) return {};
      final data = jsonDecode(_favoritesFile.readAsStringSync()) as Map;
      return Map<String, String>.from(data);
    } on FormatException {
      return {};
    } on TypeError {
      return {};
    }
  }

  Future<void> saveFavorites(Map<String, String> favorites) =>
      _atomicWriteString(_favoritesFile, jsonEncode(favorites));

  BookSummary _withDownloadMetadata(BookSummary book) {
    final file = _downloadMetadata(book.id);
    _recoverAtomicFile(file);
    try {
      if (!file.existsSync()) return book;
      final info = jsonDecode(file.readAsStringSync()) as Map;
      return book.copyWith(
        author: info['author'] as String?,
        isbn: info['isbn'] as String?,
        tags: (info['tags'] as List?)?.cast<String>(),
      );
    } on FormatException {
      return book;
    } on TypeError {
      return book;
    }
  }

  File get _repoPresetMigrationMarker =>
      File(p.join(stateDir.path, '.repos_public_preset_v1'));
  File get _demoSeededMarker => File(p.join(stateDir.path, '.demo_seeded_v1'));

  static Future<LocalStorage> openDefault() async {
    final docDir = await getApplicationDocumentsDirectory();
    final root = Directory(p.join(docDir.path, 'openbook_library'));
    final storage = LocalStorage(rootDir: root);
    await storage.ensureDirectories();
    return storage;
  }

  Future<void> ensureDirectories() async {
    if (!booksDir.existsSync()) {
      await booksDir.create(recursive: true);
    }
    if (!stateDir.existsSync()) {
      await stateDir.create(recursive: true);
    }
  }

  /// 首次启动自动展开内置示例书《山谷来信》到本地文档目录，实现零网络开箱即读。
  Future<bool> seedDemoBookIfNeeded({AssetBundle? bundle}) async {
    await ensureDirectories();
    _recoverAtomicFile(_demoSeededMarker);
    if (_demoSeededMarker.existsSync()) {
      return false;
    }

    final assetBundle = bundle ?? rootBundle;
    final manifestRaw = await assetBundle.loadString(
      'assets/demo/manifest.json',
    );
    final manifest = jsonDecode(manifestRaw) as Map<String, dynamic>;
    final bookFolder = (manifest['bookFolder'] ?? '山谷来信').toString();
    final targetBookDir = Directory(p.join(booksDir.path, bookFolder));

    if (!parser.isValidBookDir(targetBookDir)) {
      final files = manifest['files'] as List<dynamic>? ?? const <dynamic>[];
      for (final entry in files) {
        if (entry is! Map) continue;
        final assetPath = entry['asset']?.toString() ?? '';
        final targetRel = entry['target']?.toString() ?? '';
        if (assetPath.isEmpty || targetRel.isEmpty) continue;

        final bytes = await assetBundle.load(assetPath);
        final outFile = File(p.join(targetBookDir.path, targetRel));
        if (!outFile.parent.existsSync()) {
          await outFile.parent.create(recursive: true);
        }
        await outFile.writeAsBytes(
          bytes.buffer.asUint8List(bytes.offsetInBytes, bytes.lengthInBytes),
          flush: true,
        );
      }
    }

    await _atomicWriteString(
      _demoSeededMarker,
      DateTime.now().toIso8601String(),
    );
    return true;
  }

  Future<List<BookSummary>> listBooks() async {
    await ensureDirectories();
    final books = <BookSummary>[];
    final managed = CatalogService.copies(booksDir);
    if (!_restoredCatalogCopies) {
      await CatalogService.recover(booksDir);
      _restoredCatalogCopies = true;
    }
    for (final root in [booksDir, managed]) {
      if (!root.existsSync()) continue;
      for (final entity in root.listSync(followLinks: false)) {
        if (entity is! Directory || p.basename(entity.path).startsWith('.')) {
          continue;
        }
        // A killed metadata save may have left the previous project file.
        if (root == booksDir) _recoverAtomicFile(_projectFile(entity));
        final source = root == managed
            ? CatalogService.sourceLabel(entity)
            : null;
        final summary = parser.parseBookSummary(entity, catalogSource: source);
        if (summary != null) {
          books.add(source == null ? summary : _withDownloadMetadata(summary));
        }
      }
    }
    books.sort((a, b) => a.title.compareTo(b.title));
    return books;
  }

  /// 本机书稿写回项目元数据，下载书籍的个人标签保存在独立设置中。
  Future<BookSummary> updateBookMetadata({
    required String bookDirPath,
    required String author,
    required String isbn,
    required List<String> tags,
    String? title,
    BookSummary? downloadedBook,
  }) async {
    final bookDir = Directory(bookDirPath);
    final projectFile = _projectFile(bookDir);
    if (downloadedBook == null || downloadedBook.catalogSource == null) {
      _recoverAtomicFile(projectFile);
    }
    final current = parser.readProjectMeta(bookDir);
    final cleanTags = <String>[];
    for (final tag in tags) {
      final t = tag.trim();
      if (t.isNotEmpty && !cleanTags.contains(t)) {
        cleanTags.add(t);
      }
    }

    if (downloadedBook != null && downloadedBook.catalogSource != null) {
      final info = {
        'author': author.trim(),
        'isbn': isbn.trim(),
        'tags': cleanTags,
      };
      await _atomicWriteString(
        _downloadMetadata(downloadedBook.id),
        jsonEncode(info),
      );
      return _withDownloadMetadata(downloadedBook);
    }

    final updated = current.copyWith(
      title: (title != null && title.trim().isNotEmpty) ? title.trim() : null,
      author: author.trim(),
      isbn: isbn.trim(),
      tags: cleanTags,
    );

    if (!projectFile.parent.existsSync()) {
      await projectFile.parent.create(recursive: true);
    }
    const encoder = JsonEncoder.withIndent('  ');
    await _atomicWriteString(
      projectFile,
      '${encoder.convert(updated.toJson())}\n',
    );

    final source = bookDir.parent.path == CatalogService.copies(booksDir).path
        ? CatalogService.sourceLabel(bookDir)
        : null;
    final summary = parser.parseBookSummary(bookDir, catalogSource: source);
    if (summary == null) {
      throw StateError('无法重新读取书目目录：$bookDirPath');
    }
    return summary;
  }

  Future<AppSettings> loadSettings() async {
    await ensureDirectories();
    _recoverAtomicFile(settingsFile);
    if (!settingsFile.existsSync()) {
      return const AppSettings();
    }
    try {
      final decoded = jsonDecode(await settingsFile.readAsString());
      if (decoded is Map<String, dynamic>) {
        return AppSettings.fromJson(decoded);
      }
      if (decoded is Map) {
        return AppSettings.fromJson(
          decoded.map((k, v) => MapEntry(k.toString(), v)),
        );
      }
    } catch (_) {
      // Fallback to defaults if corrupted.
    }
    return const AppSettings();
  }

  Future<void> saveSettings(AppSettings settings) async {
    await ensureDirectories();
    const encoder = JsonEncoder.withIndent('  ');
    await _atomicWriteString(
      settingsFile,
      '${encoder.convert(settings.toJson())}\n',
    );
  }

  Future<Map<String, ReadingProgress>> loadAllProgress() async {
    await ensureDirectories();
    _recoverAtomicFile(progressFile);
    if (!progressFile.existsSync()) {
      return <String, ReadingProgress>{};
    }
    try {
      final decoded = jsonDecode(await progressFile.readAsString());
      if (decoded is Map) {
        final result = <String, ReadingProgress>{};
        for (final entry in decoded.entries) {
          if (entry.value is Map) {
            final map = (entry.value as Map).map(
              (k, v) => MapEntry(k.toString(), v),
            );
            result[entry.key.toString()] = ReadingProgress.fromJson(map);
          }
        }
        return result;
      }
    } catch (_) {
      // Ignore malformed progress file.
    }
    return <String, ReadingProgress>{};
  }

  Future<void> saveProgress(ReadingProgress progress) async {
    final all = _readAllProgressSync();
    all[progress.bookId] = progress;
    const encoder = JsonEncoder.withIndent('  ');
    final encoded = all.map((k, v) => MapEntry(k, v.toJson()));
    await _atomicWriteString(progressFile, '${encoder.convert(encoded)}\n');
  }

  Map<String, ReadingProgress> _readAllProgressSync() {
    _recoverAtomicFile(progressFile);
    if (!progressFile.existsSync()) {
      return <String, ReadingProgress>{};
    }
    try {
      final decoded = jsonDecode(progressFile.readAsStringSync(encoding: utf8));
      if (decoded is Map) {
        final result = <String, ReadingProgress>{};
        for (final entry in decoded.entries) {
          if (entry.value is Map) {
            final map = (entry.value as Map).map(
              (k, v) => MapEntry(k.toString(), v),
            );
            result[entry.key.toString()] = ReadingProgress.fromJson(map);
          }
        }
        return result;
      }
    } catch (_) {
      // Ignore malformed progress file.
    }
    return <String, ReadingProgress>{};
  }

  Future<List<GitRepoSource>> loadRepos() async {
    await ensureDirectories();
    _recoverAtomicFile(_repoPresetMigrationMarker);
    _recoverAtomicFile(reposFile);
    final migratedBefore = _repoPresetMigrationMarker.existsSync();
    if (!reposFile.existsSync()) {
      if (migratedBefore) return <GitRepoSource>[];
      final defaults = <GitRepoSource>[GitRepoSource.defaultPreset()];
      // Fresh installation: write the source list before the completion marker.
      await _writeRepoList(defaults.map((repo) => repo.toJson()).toList());
      await _markRepoPresetMigrated();
      return defaults;
    }
    try {
      final decoded = jsonDecode(await reposFile.readAsString());
      if (decoded is List) {
        final list = <GitRepoSource>[];
        final originalMaps = <GitRepoSource, Map<String, dynamic>>{};
        var valid = true;
        for (final item in decoded) {
          if (item is Map) {
            final original = item.map((k, v) => MapEntry(k.toString(), v));
            final repo = GitRepoSource.fromJson(original);
            list.add(repo);
            originalMaps[repo] = original;
          } else {
            valid = false;
          }
        }
        if (migratedBefore) return list;
        // A saved empty catalog is intentional; only fresh installations
        // receive an automatic default when there is no saved file.
        final migrated = valid && list.isEmpty
            ? list
            : GitRepoSource.migrateSavedSources(list);
        if (valid) {
          try {
            if (!identical(migrated, list)) {
              final jsonList = migrated
                  .map((repo) => originalMaps[repo] ?? repo.toJson())
                  .toList();
              await _writeRepoList(jsonList);
            }
            // Mark even an unchanged list or empty list as handled, otherwise
            // an explicitly removed preset would return on the next launch.
            await _markRepoPresetMigrated();
          } catch (_) {
            // Continue with the migrated list; retry on next launch.
          }
        }
        return migrated;
      }
    } catch (_) {
      // Fallback to default preset.
    }
    return migratedBefore
        ? <GitRepoSource>[]
        : <GitRepoSource>[GitRepoSource.defaultPreset()];
  }

  Future<void> saveRepos(List<GitRepoSource> repos) async {
    await ensureDirectories();
    // Explicit user saves (especially deletions) must never trigger a preset
    // migration afterwards. Complete the marker before committing the edits.
    await _markRepoPresetMigrated();
    await _writeRepoList(repos.map((repo) => repo.toJson()).toList());
  }

  Future<void> _markRepoPresetMigrated() async {
    _recoverAtomicFile(_repoPresetMigrationMarker);
    if (!_repoPresetMigrationMarker.existsSync()) {
      await _atomicWriteString(_repoPresetMigrationMarker, '1\n');
    }
  }

  Future<void> _writeRepoList(List<Map<String, dynamic>> repos) async {
    const encoder = JsonEncoder.withIndent('  ');
    await _atomicWriteString(reposFile, '${encoder.convert(repos)}\n');
  }

  static File _projectFile(Directory bookDir) =>
      File(p.join(bookDir.path, '数据', '项目.json'));

  // A backup is prepared in a unique sibling directory, fully flushed, and
  // then published under this reserved name. Nothing ever copies bytes over
  // the live target: only same-directory renames can publish a complete file.
  static File _previous(File target) => File(
    p.join(target.parent.path, '.${p.basename(target.path)}.openbook-previous'),
  );

  static String _stagingPrefix(File target) =>
      '.${p.basename(target.path)}.openbook-write-';

  void _recoverAtomicFile(File target) {
    final previous = _previous(target);
    if (previous.existsSync()) {
      // A present target is a complete committed (or unchanged) file.
      // If replacement interrupted after losing the target, restore old bytes.
      if (target.existsSync()) {
        try {
          previous.deleteSync();
        } on FileSystemException {
          // Reading complete live data is still safe; retry cleanup later.
        }
      } else {
        previous.renameSync(target.path);
      }
    }
    // On first access in this app instance, discard only our own interrupted
    // staging directories. Never promote an uncommitted temporary payload.
    if (_recoveredPaths.add(p.normalize(target.absolute.path)) &&
        target.parent.existsSync()) {
      for (final entity in target.parent.listSync(followLinks: false)) {
        if (entity is Directory &&
            p.basename(entity.path).startsWith(_stagingPrefix(target))) {
          try {
            entity.deleteSync(recursive: true);
          } on FileSystemException {
            // The staging directory is never a readable book or state file.
          }
        }
      }
    }
  }

  Future<void> _atomicWriteString(File target, String content) async {
    // No await between staging, replacement, and cleanup: this also keeps
    // saveProgress's read/modify/write serialized within the app isolate.
    _recoverAtomicFile(target);
    target.parent.createSync(recursive: true);
    final staging = target.parent.createTempSync(_stagingPrefix(target));
    final payload = File(p.join(staging.path, 'payload'));
    final previous = _previous(target);
    try {
      payload.writeAsStringSync(content, encoding: utf8, flush: true);
      if (target.existsSync()) {
        final saved = File(p.join(staging.path, 'previous'));
        saved.writeAsBytesSync(target.readAsBytesSync(), flush: true);
        saved.renameSync(previous.path);
      }
      try {
        final replace = replaceFileForTesting;
        if (replace == null) {
          payload.renameSync(target.path);
        } else {
          replace(payload, target);
        }
      } catch (_) {
        // A failed rename should not remove the destination on a normal local
        // filesystem; retain its original bytes even on an abnormal failure.
        if (previous.existsSync() && !target.existsSync()) {
          previous.renameSync(target.path);
        }
        rethrow;
      }
      // A cleanup failure does not undo the completed rename; restart will
      // recognize the live file and discard the old backup instead.
      if (previous.existsSync()) {
        try {
          previous.deleteSync();
        } on FileSystemException {
          /* retry on recovery */
        }
      }
    } finally {
      try {
        staging.deleteSync(recursive: true);
      } on FileSystemException {
        /* cleanup on next app launch */
      }
    }
  }
}

import '../data/edition_layout.dart';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';
import 'package:file_picker/file_picker.dart';
import 'package:path/path.dart' as p;

import 'catalog_service.dart';
import 'git_sync_service.dart';

/// Explicit, offline-only ingestion of standard OpenBook ZIPs. No source
/// configuration, token, HTTP client, or remote write is involved.
class LocalImportService {
  const LocalImportService({this.zipService = const GitSyncService()});
  final GitSyncService zipService;

  Future<Uint8List?> pickArchive() async {
    final selected = await FilePicker.pickFile(
      type: FileType.custom,
      allowedExtensions: ['zip'],
    );
    if (selected == null) return null;
    final length = await selected.length();
    if (length != null && length > GitSyncService.maxLocalZipBytes) {
      throw const GitSyncException('ZIP 超过 32 MiB，请分批导入');
    }
    final bytes = BytesBuilder(copy: false);
    await for (final chunk in selected.readAsByteStream()) {
      if (bytes.length + chunk.length > GitSyncService.maxLocalZipBytes) {
        throw const GitSyncException('ZIP 超过 32 MiB，请分批导入');
      }
      bytes.add(chunk);
    }
    return bytes.takeBytes();
  }

  /// Import one or more complete books as NEW private entries. Validate the
  /// entire package before publishing any book directory; never rename/replace
  /// an existing directory. Interrupted moves leave only complete books.
  Future<List<String>> importArchive(
    Uint8List bytes, {
    required Directory booksDir,
  }) async {
    final release = GitSyncService.lockLibrary(booksDir);
    Directory? staging;
    final installed = <Directory>[];
    try {
      await booksDir.create(recursive: true);
      staging = await booksDir.parent.createTemp('.local_import_');
      await GitSyncService.extractArchiveTo(bytes, staging, localBounds: true);
      final candidates = zipService.discoverBookDirectories(staging);
      if (candidates.isEmpty) {
        throw const GitSyncException('ZIP 内没有标准 OpenBook 书稿');
      }
      final candidatePaths = candidates
          .map((f) => p.canonicalize(f.path))
          .toSet();
      for (final file
          in staging
              .listSync(recursive: true, followLinks: false)
              .whereType<File>()) {
        if (p.basename(file.path) == '项目.json' &&
            p.basename(file.parent.path) == '数据' &&
            !candidatePaths.contains(p.canonicalize(file.parent.parent.path))) {
          throw const GitSyncException('ZIP 含不完整的书稿，未导入任何书籍');
        }
      }
      final names = <String>{};
      final localIdentities = <String>{};
      final localManifestIds = <String>{};
      for (final root in [booksDir, CatalogService.copies(booksDir)]) {
        if (!root.existsSync()) continue;
        for (final entity in root.listSync(followLinks: false)) {
          names.add(p.basename(entity.path).toLowerCase());
          if (root == booksDir &&
              entity is Directory &&
              !p.basename(entity.path).startsWith('.')) {
            if (zipService.parser.isValidBookDir(entity)) {
              localIdentities.add(_identity(entity, p.basename(entity.path)));
            }
            final manifestId = _existingManifestId(entity);
            if (manifestId != null) localManifestIds.add(manifestId);
          }
        }
      }
      final moves = <(Directory, Directory, String)>[];
      for (final folder in candidates) {
        final metaFile = File(p.join(folder.path, '数据', '项目.json'));
        if (!metaFile.existsSync() ||
            jsonDecode(await metaFile.readAsString()) is! Map) {
          throw const GitSyncException('书稿缺少有效的 数据/项目.json');
        }
        final meta = zipService.parser.readProjectMeta(folder);
        final rawName = folder.path == staging.path
            ? meta.title
            : p.basename(folder.path);
        final name = GitSyncService.sanitizeFolderName(rawName);
        if (RegExp(r'^r[a-f0-9]{64}$', caseSensitive: false).hasMatch(name) ||
            !names.add(name.toLowerCase()) ||
            !localIdentities.add(_identity(folder, name))) {
          throw GitSyncException('书稿已存在或身份重复：$name；未覆盖原书');
        }
        final files = folder
            .listSync(recursive: true, followLinks: false)
            .whereType<File>()
            .map(
              (f) => p
                  .relative(f.path, from: folder.path)
                  .split(p.separator)
                  .join('/'),
            )
            .toList();
        final manifest = await _verifiedManifest(folder, files);
        if (manifest != null && !localManifestIds.add(manifest['id'] as String)) {
          throw const GitSyncException('便携书目 ID 已存在；未覆盖或导入重复书籍');
        }
        await CatalogService.validateBook(
          folder,
          manifest ?? const {},
          manifest == null
              ? files
              : files.where((path) => path != "manifest.json"),
        );
        // Marker is private protection metadata, independent of the source book.
        await File(p.join(folder.path, GitSyncService.localImportMarker))
            .writeAsString('1\n', flush: true);
        moves.add((folder, Directory(p.join(booksDir.path, name)), meta.title));
      }

      for (final (folder, target, _) in moves) {
        if (FileSystemEntity.typeSync(target.path, followLinks: false) !=
            FileSystemEntityType.notFound) {
          throw GitSyncException('书稿已存在：${p.basename(target.path)}；未覆盖原书');
        }
        // Staging is a sibling on the same filesystem; this is atomic per book.
        // Synchronous check+rename prevents another isolate event in this UI
        // from taking the destination between those operations.
        folder.renameSync(target.path);
        installed.add(target);
      }
      return moves.map((move) => move.$3).toList();
    } catch (_) {
      // Roll back only directories installed by this invocation. No prior
      // book can enter this list. An abrupt app kill may leave whole books.
      for (final dir in installed.reversed) {
        if (dir.existsSync()) await dir.delete(recursive: true);
      }
      rethrow;
    } finally {
      try {
        if (staging != null && staging.existsSync()) {
          await staging.delete(recursive: true);
        }
      } finally {
        release();
      }
    }
  }

  // A legacy local ZIP may have no manifest. If it has one, integrity must
  // not be weakened by the offline import path: verify every actual file,
  // including private version records and images, before publishing the book.
  Future<Map?> _verifiedManifest(Directory folder, List<String> actual) async {
    final matches = folder
        .listSync(followLinks: false)
        .where((entry) => p.basename(entry.path).toLowerCase() == 'manifest.json')
        .toList();
    if (matches.isEmpty) return null;
    Never invalid() => throw const GitSyncException('本地书稿清单校验失败；未导入任何书籍');
    if (matches.length != 1 ||
        matches.single is! File ||
        p.basename(matches.single.path) != 'manifest.json') {
      invalid();
    }
    final manifest = matches.single as File;
    final manifestSize = await manifest.length();
    if (manifestSize <= 0 || manifestSize > (1 << 20)) invalid();
    final data = jsonDecode(await manifest.readAsString());
    if (data is! Map ||
        data['schema'] != 1 || data['schema'] is! int ||
        data['id'] is! String ||
        !RegExp(r'^[A-Za-z0-9_.-]{1,120}$').hasMatch(data['id'] as String) ||
        data['id'] == '.' || data['id'] == '..' ||
        data['edition'] is! String || !_portableEdition(data['edition'] as String) ||
        data['chapters'] is! List || data['files'] is! List ||
        data['bytes'] is! int ||
        (data['files'] as List).isEmpty ||
        (data['files'] as List).length >= GitSyncService.maxLocalEntries) {
      invalid();
    }
    final declared = data['files'] as List;
    final expected = actual.toSet()..remove('manifest.json');
    if (expected.length != declared.length ||
        expected.length + 1 != actual.length) invalid();

    final seen = <String>{};
    final spellings = <String, String>{};
    var total = manifestSize;
    for (final row in declared) {
      if (row is! Map ||
          row['path'] is! String || row['bytes'] is! int ||
          row['sha256'] is! String) invalid();
      final path = row['path'] as String;
      final size = row['bytes'] as int;
      final digest = row['sha256'] as String;
      final parts = path.split('/');
      if (parts.length < 2 || parts.length > 12 || parts.first != '数据' ||
          !_portableManifestPath(parts) ||
          utf8.encode(path).length > 600 ||
          parts.any((part) => !_safeManifestPart(part)) ||
          !seen.add(path.toLowerCase()) || !expected.remove(path) ||
          !RegExp(r'^[0-9a-f]{64}$').hasMatch(digest) ||
          size < 0 || size > GitSyncService.maxLocalFileBytes) {
        invalid();
      }
      for (var i = 1; i <= parts.length; i++) {
        final prefix = parts.take(i).join('/');
        if (spellings.putIfAbsent(prefix.toLowerCase(), () => prefix) != prefix) invalid();
      }
      total += size;
      if (total > GitSyncService.maxLocalExpandedBytes) invalid();
      final file = File(p.joinAll([folder.path, ...parts]));
      if (FileSystemEntity.typeSync(file.path, followLinks: false) != FileSystemEntityType.file ||
          await file.length() != size ||
          (await sha256.bind(file.openRead()).first).toString() != digest) invalid();
    }
    if (expected.isNotEmpty || data['bytes'] != total - manifestSize) invalid();

    final chapters = data['chapters'] as List;
    final declaredChapters = <String>{};
    if (chapters.isEmpty) invalid();
    for (final chapter in chapters) {
      if (chapter is! String || !_validChapterId(chapter) ||
          !declaredChapters.add(chapter.toLowerCase()) ||
          !actual.contains('数据/原文/$chapter.json')) invalid();
    }
    final summary = zipService.parser.parseBookSummary(folder);
    if (summary == null ||
        (!summary.editions.contains(data['edition']) &&
          (summary.editions.isNotEmpty || data['edition'] != 'V1'))) invalid();
    return data;
  }

  bool _portableManifestPath(List<String> parts) {
    if (parts.length == 2) {
      return {'项目.json', '术语库.json', '进度.md'}.contains(parts.last);
    }
    if (parts[1] == '资源') {
      return {'.jpg', '.jpeg', '.png', '.webp', '.svg', '.gif', '.avif', '.bmp'}
          .contains(p.extension(parts.last).toLowerCase());
    }
    if (parts[1] == '参考') {
      return parts.length == 3 && parts[2] == '本书约定.md' ||
          parts.length == 4 && parts[2] == '版本继承' &&
              parts[3].endsWith('.json') && _portableEdition(p.basenameWithoutExtension(parts[3]));
    }
    if (nestedEditionPath(parts)) {
      return _portableEdition(parts[3]) && parts.last.endsWith('.json') &&
          _validChapterId(p.basenameWithoutExtension(parts.last));
    }
    return parts.length == 3 && parts[2].endsWith('.json') &&
        _validChapterId(p.basenameWithoutExtension(parts[2])) &&
        parts[1] == '原文';
  }

  bool _portableEdition(String name) =>
      _safeManifestPart(name) && !name.startsWith('_') &&
      !{'译文', '原文', '资源', '源文件', '参考', '工作', '交付', '清洗', '对照',
        '脚本', '备份', '术语库', '索引'}.contains(name);

  bool _safeManifestPart(String part) =>
      part.isNotEmpty && utf8.encode(part).length <= 180 &&
      !part.startsWith('.') && !part.endsWith('.') && !part.endsWith(' ') &&
      !RegExp(r'[<>:"/\\|?*%#\x00-\x1f\x7f]').hasMatch(part) &&
      !RegExp(r'^(CON|PRN|AUX|NUL|COM[1-9¹²³]|LPT[1-9¹²³])$',
          caseSensitive: false).hasMatch(part.split('.').first.trimRight());

  bool _validChapterId(String chapter) =>
      chapter.runes.length <= 128 &&
      _safeManifestPart(chapter) &&
      RegExp(r'^[\p{L}\p{N}_-]+$', unicode: true).hasMatch(chapter);

  String? _existingManifestId(Directory book) {
    // Book IDs belong to the private library only, not downloaded copies
    // from separate source catalogs. Ignore malformed historical manifests
    // without changing their contents. Never follow a symlink or large file.
    final file = File(p.join(book.path, 'manifest.json'));
    try {
      if (FileSystemEntity.typeSync(file.path, followLinks: false) !=
          FileSystemEntityType.file ||
          file.lengthSync() > (1 << 20)) return null;
      final raw = jsonDecode(file.readAsStringSync());
      final id = raw is Map ? raw['id'] : null;
      if (id is String && id != '.' && id != '..' &&
          RegExp(r'^[A-Za-z0-9_.-]{1,120}$').hasMatch(id)) return id;
    } on FormatException {
      return null;
    } on FileSystemException {
      return null;
    }
    return null;
  }

  String _identity(Directory dir, String name) {
    final saved = zipService.parser
        .readProjectMeta(dir)
        .extraFields['reader_id'];
    if (saved is String && RegExp(r'^b[a-f0-9]{12}$').hasMatch(saved))
      return saved;
    return 'b${sha1.convert(utf8.encode(name)).toString().substring(0, 12)}';
  }
}

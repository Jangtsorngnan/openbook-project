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
  static final _busy = <String>{};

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
    final key = p.canonicalize(booksDir.path);
    if (!_busy.add(key)) throw const GitSyncException('正在导入，请稍候');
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
      for (final root in [booksDir, CatalogService.copies(booksDir)]) {
        if (!root.existsSync()) continue;
        for (final entity in root.listSync(followLinks: false)) {
          names.add(p.basename(entity.path).toLowerCase());
          if (root == booksDir &&
              entity is Directory &&
              zipService.parser.isValidBookDir(entity)) {
            localIdentities.add(_identity(entity, p.basename(entity.path)));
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
        if (!names.add(name.toLowerCase()) ||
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
        await CatalogService.validateBook(folder, const {}, files);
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
        _busy.remove(key);
      }
    }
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

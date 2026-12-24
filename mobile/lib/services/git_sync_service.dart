import 'dart:io';
import 'dart:typed_data';

import 'package:archive/archive.dart' hide ZLibDecoder;
import 'package:http/http.dart' as http;
import 'package:path/path.dart' as p;

import '../data/openbook_parser.dart';
import '../models/reader_models.dart';

class GitSyncException implements Exception {
  const GitSyncException(this.message);

  final String message;

  @override
  String toString() => message;
}

/// 纯 Dart 实现的跨平台 Git 书库拉取服务（Android 与 iOS 沙盒均无需外部 git 二进制）。
class GitSyncService {
  const GitSyncService({this.parser = const OpenBookParser()});

  final OpenBookParser parser;

  /// 将常见 Git 仓库地址（GitHub / Gitee / GitLab / 直连 ZIP / 自定义主机）转换为分支 ZIP 归档下载地址。
  static Uri resolveArchiveUrl(String rawRepoUrl, {String branch = 'main'}) {
    var trimmed = rawRepoUrl.trim();
    if (trimmed.isEmpty) {
      throw const GitSyncException('请输入有效的 Git 仓库或 ZIP 地址');
    }

    // Support SSH-style git@host:owner/repo(.git) URLs.
    final sshMatch = RegExp(r'^git@([^:]+):(.+)$').firstMatch(trimmed);
    if (sshMatch != null) {
      trimmed = 'https://${sshMatch.group(1)}/${sshMatch.group(2)}';
    } else if (!trimmed.startsWith('http://') &&
        !trimmed.startsWith('https://')) {
      trimmed = 'https://$trimmed';
    }

    final parsed = Uri.tryParse(trimmed);
    if (parsed == null || parsed.host.isEmpty) {
      throw GitSyncException('无法解析仓库地址：$rawRepoUrl');
    }

    // Direct .zip archive URL.
    if (parsed.path.toLowerCase().endsWith('.zip')) {
      return parsed;
    }

    var effectiveBranch = branch.trim().isEmpty ? 'main' : branch.trim();
    var segments = parsed.pathSegments.where((s) => s.isNotEmpty).toList();
    if (segments.isEmpty) {
      throw GitSyncException('仓库路径不完整：$rawRepoUrl');
    }

    // Strip trailing .git from repo segment.
    segments = segments.map((seg) {
      return seg.endsWith('.git') ? seg.substring(0, seg.length - 4) : seg;
    }).toList();

    final host = parsed.host.toLowerCase();

    // GitHub: https://github.com/<owner>/<repo> [/tree/<branch>]
    if (host == 'github.com' || host == 'www.github.com') {
      if (segments.length < 2) {
        throw GitSyncException('GitHub 仓库地址需包含 owner/repo：$rawRepoUrl');
      }
      final owner = segments[0];
      final repo = segments[1];
      if (segments.length >= 4 && segments[2] == 'tree') {
        effectiveBranch = segments.sublist(3).join('/');
      }
      final encodedBranch = effectiveBranch
          .split('/')
          .map(Uri.encodeComponent)
          .join('/');
      return Uri.parse(
        'https://github.com/$owner/$repo/archive/refs/heads/$encodedBranch.zip',
      );
    }

    // Gitee: https://gitee.com/<owner>/<repo> [/tree/<branch>]
    if (host == 'gitee.com' || host == 'www.gitee.com') {
      if (segments.length < 2) {
        throw GitSyncException('Gitee 仓库地址需包含 owner/repo：$rawRepoUrl');
      }
      final owner = segments[0];
      final repo = segments[1];
      if (segments.length >= 4 && segments[2] == 'tree') {
        effectiveBranch = segments.sublist(3).join('/');
      }
      final encodedBranch = Uri.encodeComponent(effectiveBranch);
      return Uri.parse(
        'https://gitee.com/$owner/$repo/repository/archive/$encodedBranch.zip',
      );
    }

    // GitLab: https://gitlab.com/<group...>/<repo> [/-/tree/<branch>]
    if (host == 'gitlab.com' || host.contains('gitlab')) {
      final dashIndex = segments.indexOf('-');
      final repoSegments = dashIndex > 0
          ? segments.sublist(0, dashIndex)
          : segments;
      if (dashIndex > 0 &&
          segments.length > dashIndex + 2 &&
          segments[dashIndex + 1] == 'tree') {
        effectiveBranch = segments.sublist(dashIndex + 2).join('/');
      }
      if (repoSegments.length < 2) {
        throw GitSyncException('GitLab 仓库地址不完整：$rawRepoUrl');
      }
      final repoPath = repoSegments.join('/');
      final repoName = repoSegments.last;
      final encodedBranch = Uri.encodeComponent(effectiveBranch);
      final safeBranchFile = effectiveBranch.replaceAll('/', '-');
      final scheme = parsed.scheme;
      final portPart = parsed.hasPort ? ':${parsed.port}' : '';
      return Uri.parse(
        '$scheme://${parsed.host}$portPart/$repoPath/-/archive/$encodedBranch/$repoName-$safeBranchFile.zip',
      );
    }

    // Generic Git forge (Gitea / Forgejo / custom): <origin>/<path>/archive/<branch>.zip
    final repoPath = segments.join('/');
    final encodedBranch = Uri.encodeComponent(effectiveBranch);
    final portPart = parsed.hasPort ? ':${parsed.port}' : '';
    return Uri.parse(
      '${parsed.scheme}://${parsed.host}$portPart/$repoPath/archive/$encodedBranch.zip',
    );
  }

  /// 校验 ZIP 条目路径安全性，严格拦截 zip-slip 路径穿越、绝对路径与驱动器前缀。
  static String validateZipEntryPath(String rawName) {
    final normalized = rawName.replaceAll('\\', '/').trim();
    if (normalized.isEmpty) {
      throw const GitSyncException('归档包含空文件路径');
    }
    if (normalized.contains('\u0000')) {
      throw const GitSyncException('归档包含非法空字节路径');
    }
    if (normalized.startsWith('/') ||
        RegExp(r'^[a-zA-Z]:').hasMatch(normalized)) {
      throw GitSyncException('检测到不安全的绝对路径：$rawName');
    }

    final parts = normalized.split('/').where((seg) => seg.isNotEmpty).toList();
    for (final seg in parts) {
      if (seg == '..' || seg == '.') {
        throw GitSyncException('检测到不安全的路径穿越条目：$rawName');
      }
    }
    return parts.join('/');
  }

  /// 从远程 Git 仓库下载分支 ZIP 并原子同步到本地书库目录。
  Future<SyncResult> syncRepository(
    GitRepoSource source, {
    required Directory booksDir,
    void Function(SyncProgress progress)? onProgress,
    http.Client? client,
  }) async {
    var archiveUri = resolveArchiveUrl(source.url, branch: source.branch);
    final headers = <String, String>{
      'User-Agent': 'OpenBook-Mobile/1.0',
      'Accept': 'application/zip, application/octet-stream, */*',
    };

    final token = source.token.trim();
    if (token.isNotEmpty) {
      if (archiveUri.host.toLowerCase().contains('gitee.com')) {
        final params = Map<String, String>.from(archiveUri.queryParameters);
        params['access_token'] = token;
        archiveUri = archiveUri.replace(queryParameters: params);
      } else {
        headers['Authorization'] = 'Bearer $token';
      }
    }

    onProgress?.call(
      SyncProgress(
        stage: SyncStage.downloading,
        message: '正在连接 ${archiveUri.host} 拉取分支 ${source.branch}…',
      ),
    );

    final ownClient = client == null;
    final httpClient = client ?? http.Client();
    try {
      final request = http.Request('GET', archiveUri)..headers.addAll(headers);
      final response = await httpClient.send(request);

      if (response.statusCode == 401 || response.statusCode == 403) {
        throw const GitSyncException('仓库鉴权失败（401/403），如为私有书库请填写有效 Token');
      }
      if (response.statusCode == 404) {
        throw GitSyncException(
          '未找到仓库或分支 "${source.branch}"（HTTP 404），请检查仓库地址与分支名',
        );
      }
      if (response.statusCode < 200 || response.statusCode >= 300) {
        throw GitSyncException('拉取书库失败（HTTP ${response.statusCode}）');
      }

      final totalBytes = response.contentLength ?? 0;
      final builder = BytesBuilder(copy: false);
      var receivedBytes = 0;

      await for (final chunk in response.stream) {
        builder.add(chunk);
        receivedBytes += chunk.length;
        onProgress?.call(
          SyncProgress(
            stage: SyncStage.downloading,
            message: totalBytes > 0
                ? '正在下载书库归档：${_formatBytes(receivedBytes)} / ${_formatBytes(totalBytes)}'
                : '正在下载书库归档：${_formatBytes(receivedBytes)}',
            receivedBytes: receivedBytes,
            totalBytes: totalBytes,
            fraction: totalBytes > 0
                ? (receivedBytes / totalBytes).clamp(0.0, 1.0)
                : null,
          ),
        );
      }

      return await extractAndApplyArchiveBytes(
        builder.takeBytes(),
        booksDir: booksDir,
        source: source,
        onProgress: onProgress,
      );
    } on GitSyncException {
      rethrow;
    } catch (e) {
      throw GitSyncException('网络拉取异常：$e');
    } finally {
      if (ownClient) {
        httpClient.close();
      }
    }
  }

  /// 校验解压 ZIP 字节流并原子更新本地有效 OpenBook 书籍目录（不影响已有阅读进度）。
  Future<SyncResult> extractAndApplyArchiveBytes(
    Uint8List zipBytes, {
    required Directory booksDir,
    required GitRepoSource source,
    void Function(SyncProgress progress)? onProgress,
  }) async {
    if (zipBytes.isEmpty) {
      throw const GitSyncException('下载的归档为空，无法同步书库');
    }
    if (!booksDir.existsSync()) {
      await booksDir.create(recursive: true);
    }

    onProgress?.call(
      const SyncProgress(
        stage: SyncStage.extracting,
        message: '正在安全校验并解压书库归档…',
        fraction: 0.1,
      ),
    );

    final stagingRoot = Directory(
      p.join(
        booksDir.parent.path,
        '.sync_staging_${DateTime.now().microsecondsSinceEpoch}',
      ),
    );
    await stagingRoot.create(recursive: true);
    void Function()? release;
    try {
      release = lockLibrary(booksDir);
      await extractArchiveTo(zipBytes, stagingRoot, onProgress: onProgress);

      final discoveredBooks = discoverBookDirectories(stagingRoot);
      if (discoveredBooks.isEmpty) {
        throw const GitSyncException(
          '归档中未发现有效的 OpenBook 书籍目录（需包含 数据/原文/*.json）',
        );
      }

      onProgress?.call(
        SyncProgress(
          stage: SyncStage.applying,
          message: '发现 ${discoveredBooks.length} 本有效书籍，正在原子写入本地书库…',
          fraction: 0.0,
        ),
      );

      // Local imports are private handbooks, never a target of the legacy
      // whole-archive replacement operation. Preflight before any writes.
      for (final stagedBookDir in discoveredBooks) {
        final meta = parser.readProjectMeta(stagedBookDir);
        final name = stagedBookDir.path == stagingRoot.path
            ? meta.title
            : p.basename(stagedBookDir.path);
        if (File(
          p.join(booksDir.path, sanitizeFolderName(name), localImportMarker),
        ).existsSync()) {
          throw GitSyncException('本机导入书稿受保护：$name');
        }
      }
      final addedBooks = <String>[];
      final updatedBooks = <String>[];

      for (var i = 0; i < discoveredBooks.length; i++) {
        final stagedBookDir = discoveredBooks[i];
        final meta = parser.readProjectMeta(stagedBookDir);
        final rawDirName = stagedBookDir.path == stagingRoot.path
            ? meta.title
            : p.basename(stagedBookDir.path);
        final folderName = sanitizeFolderName(
          rawDirName.isEmpty ? meta.title : rawDirName,
        );

        final targetDir = Directory(p.join(booksDir.path, folderName));
        final existed = targetDir.existsSync();
        await _atomicReplaceDirectory(stagedBookDir, targetDir);

        if (existed) {
          updatedBooks.add(meta.title);
        } else {
          addedBooks.add(meta.title);
        }

        onProgress?.call(
          SyncProgress(
            stage: SyncStage.applying,
            message:
                '正在更新书目（${i + 1} / ${discoveredBooks.length}）：${meta.title}',
            fraction: (i + 1) / discoveredBooks.length,
          ),
        );
      }

      final result = SyncResult(
        repoName: source.name,
        repoUrl: source.url,
        branch: source.branch,
        addedBooks: addedBooks,
        updatedBooks: updatedBooks,
        totalBooksInArchive: discoveredBooks.length,
        syncedAt: DateTime.now(),
      );

      onProgress?.call(
        SyncProgress(
          stage: SyncStage.done,
          message: '同步完成：新增 ${addedBooks.length} 本，更新 ${updatedBooks.length} 本',
          fraction: 1.0,
        ),
      );

      return result;
    } finally {
      release?.call();
      if (stagingRoot.existsSync()) {
        try {
          await stagingRoot.delete(recursive: true);
        } catch (_) {
          // Best-effort cleanup of temp staging dir.
        }
      }
    }
  }

  static final _libraryWrites = <String>{};

  /// One writer for legacy whole ZIP and explicit private imports.
  static void Function() lockLibrary(Directory booksDir) {
    final key = p.canonicalize(booksDir.path);
    if (!_libraryWrites.add(key)) {
      throw const GitSyncException('书库正在写入，请稍候重试');
    }
    return () => _libraryWrites.remove(key);
  }

  static const localImportMarker = '.openbook-local-import';
  static const maxLocalZipBytes = 32 << 20;
  static const maxLocalFileBytes = 32 << 20;
  static const maxLocalExpandedBytes = 160 << 20;
  static const maxLocalEntries = 2500;

  /// Shared extraction; the local picker enables bounded archive validation.
  static Future<void> extractArchiveTo(
    Uint8List zipBytes,
    Directory stagingRoot, {
    bool localBounds = false,
    void Function(SyncProgress progress)? onProgress,
  }) async {
    if (zipBytes.isEmpty ||
        (localBounds && zipBytes.length > maxLocalZipBytes)) {
      throw const GitSyncException('ZIP 为空或超过 32 MiB');
    }
    final expectedEntries = localBounds
        ? _validateLocalZipBounds(zipBytes)
        : null;
    Archive archive;
    try {
      archive = ZipDecoder().decodeBytes(zipBytes, verify: localBounds);
    } catch (e) {
      throw const GitSyncException('归档解压失败（非有效 ZIP 文件）');
    }
    final canonicalStaging = p.canonicalize(stagingRoot.path);
    final totalFiles = archive.files.length;
    if (localBounds &&
        (totalFiles > maxLocalEntries || totalFiles != expectedEntries)) {
      throw const GitSyncException('ZIP 包含太多条目');
    }
    var expanded = 0;
    var processed = 0;
    final names = <String>{};
    // Validate declared sizes before accessing lazy decompressed contents.
    for (final entry in archive.files) {
      final safeRel = validateZipEntryPath(entry.name);
      if (entry.isSymbolicLink) {
        throw const GitSyncException('归档不允许包含符号链接');
      }
      if (localBounds) {
        if (!names.add(safeRel.toLowerCase())) {
          throw const GitSyncException('ZIP 含重复路径');
        }
        if (entry.isFile) {
          expanded += entry.size;
          if (entry.size < 0 ||
              entry.size > maxLocalFileBytes ||
              expanded > maxLocalExpandedBytes) {
            throw const GitSyncException('ZIP 解压体积超限');
          }
        }
      }
    }
    expanded = 0;
    for (final entry in archive.files) {
      processed++;
      final safeRel = validateZipEntryPath(entry.name);
      final targetPath = p.canonicalize(p.join(canonicalStaging, safeRel));
      if (!p.isWithin(canonicalStaging, targetPath)) {
        throw const GitSyncException('检测到路径穿越条目');
      }
      if (entry.isFile) {
        final content = entry.content as List<int>;
        if (localBounds) {
          expanded += content.length;
          if (content.length != entry.size ||
              content.length > maxLocalFileBytes ||
              expanded > maxLocalExpandedBytes) {
            throw const GitSyncException('ZIP 解压体积或声明不符');
          }
        }
        final outFile = File(targetPath);
        await outFile.parent.create(recursive: true);
        await outFile.writeAsBytes(content, flush: false);
      } else {
        await Directory(targetPath).create(recursive: true);
      }
      if (processed == totalFiles || processed % 25 == 0) {
        onProgress?.call(
          SyncProgress(
            stage: SyncStage.extracting,
            message: '正在解压文件（$processed / $totalFiles）…',
            fraction: totalFiles > 0 ? processed / totalFiles : 1.0,
          ),
        );
      }
    }
  }

  /// Scan ordinary ZIP central/local headers and verify actual compressed
  /// output in bounded chunks before the archive library materializes it.
  /// ZIP64, encrypted, split, and unusual compression are not needed for
  /// the small private import path.
  static int _validateLocalZipBounds(Uint8List bytes) {
    final data = ByteData.sublistView(bytes);
    int u16(int offset) => data.getUint16(offset, Endian.little);
    int u32(int offset) => data.getUint32(offset, Endian.little);
    Never bad() => throw const GitSyncException('ZIP 归档不完整、不支持或解压体积超限');
    var eocd = -1;
    for (var i = bytes.length - 22; i >= 0 && i >= bytes.length - 65557; i--) {
      if (u32(i) == 0x06054b50 && i + 22 + u16(i + 20) == bytes.length) {
        eocd = i;
        break;
      }
    }
    if (eocd < 0 || u16(eocd + 4) != 0 || u16(eocd + 6) != 0) bad();
    final entries = u16(eocd + 10);
    if (entries == 0 || entries > maxLocalEntries || entries != u16(eocd + 8))
      bad();
    final central = u32(eocd + 16);
    if (central + u32(eocd + 12) != eocd) bad();
    var cursor = central;
    var total = 0;
    final rawNames = <String>{};
    for (var i = 0; i < entries; i++) {
      if (cursor < 0 || cursor + 46 > eocd || u32(cursor) != 0x02014b50) bad();
      final flags = u16(cursor + 8), method = u16(cursor + 10);
      final compressed = u32(cursor + 20), plain = u32(cursor + 24);
      final nameLength = u16(cursor + 28);
      final next =
          cursor + 46 + nameLength + u16(cursor + 30) + u16(cursor + 32);
      final local = u32(cursor + 42);
      if (nameLength == 0 ||
          next > eocd ||
          local + 30 > central ||
          u32(local) != 0x04034b50 ||
          u16(local + 6) != flags ||
          u16(local + 8) != method ||
          u16(local + 26) != nameLength ||
          flags & 1 != 0 ||
          (method != 0 && method != 8) ||
          plain > maxLocalFileBytes ||
          u16(cursor + 34) != 0)
        bad();
      final descriptor = (flags & 8) != 0;
      bool consistent(int localValue, int centralValue) =>
          localValue == centralValue || (descriptor && localValue == 0);
      if (!consistent(u32(local + 14), u32(cursor + 16)) ||
          !consistent(u32(local + 18), compressed) ||
          !consistent(u32(local + 22), plain)) {
        bad();
      }
      total += plain;
      if (total > maxLocalExpandedBytes) bad();
      final start = local + 30 + nameLength + u16(local + 28);
      if (start > central || start + compressed > central) bad();
      final rawName = bytes.sublist(cursor + 46, cursor + 46 + nameLength);
      if (!rawNames.add(String.fromCharCodes(rawName).toLowerCase())) bad();
      for (var j = 0; j < nameLength; j++) {
        if (bytes[local + 30 + j] != rawName[j]) bad();
      }
      if (method == 0) {
        if (compressed != plain) bad();
      } else {
        try {
          final counter = _ZipCountSink(plain);
          final decoder = ZLibDecoder(raw: true)
              .startChunkedConversion(counter);
          for (var j = 0; j < compressed; j += 4096) {
            final end = j + 4096 < compressed ? j + 4096 : compressed;
            decoder.add(Uint8List.sublistView(bytes, start + j, start + end));
          }
          decoder.close();
          if (counter.count != plain) bad();
        } catch (_) {
          bad();
        }
      }
      cursor = next;
    }
    if (cursor != eocd) bad();
    return entries;
  }

  List<Directory> discoverBookDirectories(Directory root) {
    final results = <Directory>[];
    void walk(Directory current, int depth) {
      if (depth > 4) return;
      if (parser.isValidBookDir(current)) {
        results.add(current);
        return;
      }
      for (final entity in current.listSync(followLinks: false)) {
        if (entity is! Directory) continue;
        final name = p.basename(entity.path);
        if (name.startsWith('.') || name == '__MACOSX') continue;
        walk(entity, depth + 1);
      }
    }

    walk(root, 0);
    return results;
  }

  Future<void> _atomicReplaceDirectory(
    Directory sourceDir,
    Directory targetDir,
  ) async {
    final stamp = DateTime.now().microsecondsSinceEpoch;
    final tmpTarget = Directory(
      p.join(
        targetDir.parent.path,
        '.tmp_${p.basename(targetDir.path)}_$stamp',
      ),
    );
    final backupTarget = Directory(
      p.join(
        targetDir.parent.path,
        '.bak_${p.basename(targetDir.path)}_$stamp',
      ),
    );

    await _copyDirectory(sourceDir, tmpTarget);

    var movedExisting = false;
    try {
      if (targetDir.existsSync()) {
        await targetDir.rename(backupTarget.path);
        movedExisting = true;
      }
      await tmpTarget.rename(targetDir.path);
      if (movedExisting && backupTarget.existsSync()) {
        await backupTarget.delete(recursive: true);
      }
    } catch (e) {
      // Roll back to preserve existing book intact on failure.
      if (movedExisting &&
          !targetDir.existsSync() &&
          backupTarget.existsSync()) {
        await backupTarget.rename(targetDir.path);
      }
      if (tmpTarget.existsSync()) {
        await tmpTarget.delete(recursive: true);
      }
      rethrow;
    }
  }

  Future<void> _copyDirectory(Directory source, Directory destination) async {
    await destination.create(recursive: true);
    for (final entity in source.listSync(followLinks: false)) {
      final destPath = p.join(destination.path, p.basename(entity.path));
      if (entity is File) {
        await entity.copy(destPath);
      } else if (entity is Directory) {
        await _copyDirectory(entity, Directory(destPath));
      }
    }
  }

  static String sanitizeFolderName(String raw) {
    final cleaned = raw
        .trim()
        .replaceAll(RegExp(r'[<>:"/\\|?*\x00-\x1F]'), '_')
        .replaceAll(RegExp(r'^\.+'), '');
    return cleaned.isEmpty ? 'openbook_item' : cleaned;
  }

  static String _formatBytes(int bytes) {
    if (bytes < 1024) return '$bytes B';
    if (bytes < 1024 * 1024) {
      return '${(bytes / 1024).toStringAsFixed(1)} KB';
    }
    return '${(bytes / (1024 * 1024)).toStringAsFixed(2)} MB';
  }
}

class _ZipCountSink implements Sink<List<int>> {
  _ZipCountSink(this.limit);
  final int limit;
  int count = 0;
  @override
  void add(List<int> data) {
    count += data.length;
    if (count > limit)
      throw const FormatException('ZIP output exceeds declared size');
  }

  @override
  void close() {}
}

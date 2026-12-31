import 'dart:convert';
import 'dart:io';

import 'package:crypto/crypto.dart';
import 'package:flutter/services.dart';
import 'package:path/path.dart' as p;

/// Stage the immutable bundle made from app/web, never a network URL.
/// This runs only in the POC and touches only its dedicated web directory.
Future<void> stageLocalWebAssets(Directory root) async {
  final raw = await rootBundle.loadString('assets/web_poc/manifest.json');
  final manifest = jsonDecode(raw);
  if (manifest is! Map<String, dynamic> || manifest['files'] is! Map) {
    throw const FormatException('本机网页清单无效');
  }
  final files = manifest['files'] as Map;
  if (files.isEmpty || !files.containsKey('index.html')) {
    throw const FormatException('本机网页资源缺失');
  }
  final temp = await root.createTemp('web-stage-');
  final target = Directory(p.join(root.path, 'web'));
  Directory? backup;
  try {
    for (final entry in files.entries) {
      final name = entry.key;
      final digest = entry.value;
      if (name is! String ||
          !RegExp(r'^[A-Za-z0-9][A-Za-z0-9._-]*\.[A-Za-z0-9]+$').hasMatch(name) ||
          digest is! String ||
          !RegExp(r'^[0-9a-f]{64}$').hasMatch(digest)) {
        throw const FormatException('本机网页文件名或摘要无效');
      }
      final data = await rootBundle.load('assets/web_poc/$name');
      final bytes = data.buffer.asUint8List(data.offsetInBytes, data.lengthInBytes);
      if (sha256.convert(bytes).toString() != digest) {
        throw const FormatException('本机网页文件校验失败');
      }
      await File(p.join(temp.path, name)).writeAsBytes(bytes, flush: true);
    }
    if (await FileSystemEntity.type(target.path, followLinks: false) ==
        FileSystemEntityType.directory) {
      final backupDir = await root.createTemp('web-backup-');
      await backupDir.delete();
      backup = await target.rename(backupDir.path);
    } else if (await FileSystemEntity.type(target.path, followLinks: false) !=
        FileSystemEntityType.notFound) {
      throw StateError('网页资源路径不是普通目录');
    }
    await temp.rename(target.path);
    if (backup != null) await backup.delete(recursive: true);
  } catch (_) {
    if (backup != null && !await target.exists()) {
      await backup.rename(target.path);
    }
    if (await temp.exists()) await temp.delete(recursive: true);
    rethrow;
  }
}

/// No old/private data is imported. Only the existing synthetic demo.
Future<void> stageSyntheticBook(Directory root) async {
  final books = Directory(p.join(root.path, 'books'));
  await books.create(recursive: true);
  final data = Directory(p.join(books.path, 'POC-demo', '数据'));
  final targets = {
    'assets/demo/project.json': p.join(data.path, '项目.json'),
    'assets/demo/source_C001.json': p.join(data.path, '原文', 'C001.json'),
    'assets/demo/v1_C001.json': p.join(data.path, '译文', 'zh', 'V1', 'C001.json'),
  };
  for (final entry in targets.entries) {
    final f = File(entry.value);
    await f.parent.create(recursive: true);
    final b = await rootBundle.load(entry.key);
    await f.writeAsBytes(
      b.buffer.asUint8List(b.offsetInBytes, b.lengthInBytes),
      flush: true,
    );
  }
}

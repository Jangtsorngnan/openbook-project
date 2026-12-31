import 'dart:io';

import 'package:path/path.dart' as p;

final _language = RegExp(r'^[a-z]{2,3}(?:-[a-z0-9]{2,8})*$');

bool nestedEditionPath(List<String> parts) =>
    parts.length == 5 &&
    parts.first == '数据' &&
    parts[1] == '译文' &&
    _language.hasMatch(parts[2]);

/// Keep the ID stable for drafts and progress even after a directory move.
Map<String, Directory> editionFolders(Directory data) {
  final result = <String, Directory>{};
  final ids = <String>{};
  void add(Directory dir) {
    final id = p.basename(dir.path);
    if (id.startsWith('.') || id.startsWith('_') ||
        const {'原文', '译文', '资源', '源文件', '参考', '工作', '交付', '清洗',
          '对照', '脚本', '备份', '术语库', '索引', 'parts'}.contains(id)) return;
    if (!ids.add(id.toLowerCase())) throw FormatException('版次 ID 重复 $id');
    result[id] = dir;
  }

  if (!data.existsSync()) return result;
  for (final entry in data.listSync(followLinks: false).whereType<Directory>()) {
    if (p.basename(entry.path) != '译文') continue;
    for (final lang in entry.listSync(followLinks: false).whereType<Directory>()) {
      if (!_language.hasMatch(p.basename(lang.path))) continue;
      lang.listSync(followLinks: false).whereType<Directory>().forEach(add);
    }
  }
  return result;
}

File editionFile(String book, String id, String chapter) {
  final data = Directory(p.join(book, '数据'));
  final dir = editionFolders(data)[id];
  return File(p.join(dir?.path ?? p.join(data.path, '译文', 'und', id), '$chapter.json'));
}

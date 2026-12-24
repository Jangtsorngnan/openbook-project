import 'book_models.dart';

/// Read-only projection of optional bibliographic fields. Never guesses ISBNs
/// from a top-level legacy field, nor transfers between different editions.
List<({String title, List<String> lines})> bookBibliography(
  Map<String, dynamic> meta, String edition,
) {
  final sections = <({String title, List<String> lines})>[];
  String text(Object? v, int limit) {
    if (v is! String) return '';
    final value = v.trim();
    return value.runes.length <= limit &&
            !RegExp(r'[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]').hasMatch(value)
        ? value
        : '';
  }
  String isbn(Object? value) {
    final v = value is String ? value.replaceAll(RegExp(r'[\s-]'), '').toUpperCase() : '';
    if (RegExp(r'^\d{9}[\dX]$').hasMatch(v)) {
      var sum = 0;
      for (var i = 0; i < 10; i++) {
        sum += (v[i] == 'X' ? 10 : int.parse(v[i])) * (10 - i);
      }
      if (sum % 11 == 0) return v;
    }
    if (RegExp(r'^97[89]\d{10}$').hasMatch(v)) {
      var sum = 0;
      for (var i = 0; i < 13; i++) {
        sum += int.parse(v[i]) * (i.isEven ? 1 : 3);
      }
      if (sum % 10 == 0) return v;
    }
    return '';
  }

  String url(Object? value) {
    final raw = text(value, 2048);
    final authority = RegExp(r'^https?://([^/#]+)', caseSensitive: false).firstMatch(raw)?.group(1);
    if (authority == null || authority.contains('@') || RegExp(r'[\s\\?]').hasMatch(raw)) return '';
    final parsed = Uri.tryParse(raw);
    if (parsed == null || !['http', 'https'].contains(parsed.scheme) ||
        ![80, 443].contains(parsed.port)) return '';
    final host = parsed.host.toLowerCase().replaceFirst(RegExp(r'\.+$'), '');
    if (!RegExp(r'^(?:[a-z0-9-]+\.)+[a-z][a-z0-9-]*$').hasMatch(host) ||
        RegExp(r'\.(local|localhost|lan|internal|home\.arpa|invalid|onion)$').hasMatch(host)) return '';
    return raw;
  }

  const labels = {
    'title': '书名', 'author': '作者', 'translator': '译者', 'editor': '编者',
    'publisher': '出版社', 'year': '年份', 'pages': '页码', 'isbn': 'ISBN',
    'source_url': '底本地址', 'description': '说明', 'coverage': '收录范围', 'language': '语言',
  };
  void section(String title, Object? record, List<String> keys) {
    if (record is! Map) return;
    final lines = <String>[];
    for (final key in keys) {
      final raw = record[key];
      final value = switch (key) {
        'year' => raw is int && raw > 0 && raw <= 9999 ? '$raw' : '',
        'isbn' => isbn(raw),
        'source_url' => url(raw),
        'language' => normalizeBookLanguage(raw) ?? '',
        'description' || 'coverage' => text(raw, 2000),
        _ => text(raw, 300),
      };
      if (value.isNotEmpty) lines.add(key == 'description' ? value : '${labels[key]}：$value');
    }
    if (lines.isNotEmpty) sections.add((title: title, lines: lines));
  }

  section('作品简介', meta, ['description']);
  section('原文底本', meta['source_edition'], ['title','editor','publisher','year','pages','isbn','source_url','description']);
  final editions = meta['edition_metadata'];
  if (editions is Map) {
    section('当前译本', editions[edition], ['title','translator','year','isbn','coverage','description']);
  }
  final references = meta['reference_editions'];
  if (references is List) {
    for (final reference in references.take(20)) {
      section('参考版本', reference, ['title','author','editor','translator','publisher','year','pages','isbn','language','source_url','description']);
    }
  }
  return sections;
}

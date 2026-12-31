import '../data/edition_layout.dart';
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';
import 'package:http/http.dart' as http;
import 'package:path/path.dart' as p;
import 'package:xml/xml.dart';

import '../data/openbook_parser.dart';
import '../models/book_models.dart';
import '../models/reader_models.dart';
import 'git_sync_service.dart';

Never _invalid(String message) => throw GitSyncException(message);

String _hash(List<int> bytes) => sha256.convert(bytes).toString();
String _digest(dynamic value) {
  if (value is! String || !RegExp(r'^[a-fA-F0-9]{64}$').hasMatch(value)) {
    _invalid('书库清单缺少有效校验值');
  }
  return value.toLowerCase();
}

List<String> _parts(dynamic value) {
  if (value is! String ||
      value.isEmpty ||
      value.length > 1024 ||
      RegExp(r'[\\%:?#\x00-\x1f]').hasMatch(value)) {
    _invalid('书库清单包含无效的相对路径');
  }
  final parts = value.split('/');
  if (parts.any(
    (s) => s.isEmpty || s.startsWith('.') || s.endsWith(' ') || s.endsWith('.'),
  )) {
    _invalid('书库清单路径无效');
  }
  return parts;
}

Uri _relative(Uri base, dynamic relative) => base.replace(
  pathSegments: [
    ...base.pathSegments.take(base.pathSegments.length - 1),
    ..._parts(relative),
  ],
);

class CatalogBook {
  CatalogBook._(
    this.catalog,
    this.sourceName,
    this.id,
    this.title,
    this.languages,
    this.manifest,
    this.digest,
    this.bytes,
    this.author,
    this.sourceLanguage,
    this.translationLanguages,
    this.defaultTranslationLanguage,
    this.coverUri,
    this.fallbackManifest,
    this.fallbackCover,
  );

  final Uri catalog, manifest;
  final Uri? coverUri, fallbackManifest, fallbackCover;
  final String author;
  final String? sourceLanguage, defaultTranslationLanguage;
  final List<String> translationLanguages;
  final String sourceName, id, title, languages, digest;
  final int? bytes;
  String get localId => CatalogService.localId(catalog, id);

  BookSummary shelfSummary({String? coverPath}) => BookSummary(
    id: localId,
    dirPath: '',
    title: title,
    author: author,
    isbn: '',
    defaultEdition: translationLanguages.contains(defaultTranslationLanguage)
        ? 'catalog-${translationLanguages.indexOf(defaultTranslationLanguage!)}'
        : '',
    editions: [
      for (var i = 0; i < translationLanguages.length; i++) 'catalog-$i',
    ],
    editionLanguages: {
      for (var i = 0; i < translationLanguages.length; i++)
        'catalog-$i': translationLanguages[i],
    },
    sourceLanguage: sourceLanguage,
    startChapter: '',
    chapterIds: const [],
    tags: const [],
    coverPath: coverPath,
  );
}

class RegisteredCatalogs {
  const RegisteredCatalogs(this.sources, {this.stale = false});
  final List<GitRepoSource> sources;
  final bool stale;
}

/// Manifest downloads never silently fall back to a whole archive or forward Git credentials.
class CatalogService {
  const CatalogService({this.defaultClient});
  final http.Client? defaultClient;
  static const _receipt = '.openbook-receipt.json';
  static const _maxFile = 32 << 20, _maxBook = 160 << 20, _maxFiles = 2500;
  static final _busy = <String>{};
  static Directory copies(Directory booksDir) =>
      Directory(p.join(booksDir.parent.path, 'catalog-copies'));
  static String localId(Uri catalog, String id) {
    final sourceId = _hash(utf8.encode(catalog.toString()));
    return 'r${_hash(utf8.encode('$sourceId:$id'))}';
  }

  static Uri _canonicalCatalog(Uri uri) {
    if (uri.host != 'raw.githubusercontent.com' ||
        uri.pathSegments.length < 4) {
      return uri;
    }
    final segments = uri.pathSegments.toList();
    segments[0] = segments[0].toLowerCase();
    segments[1] = segments[1].toLowerCase();
    return uri.replace(pathSegments: segments);
  }

  static Uri catalogUri(GitRepoSource source) {
    final text = source.url.trim();
    if (text.length > 1024 || text.contains('\\')) {
      _invalid('书库地址无效');
    }
    final uri = Uri.tryParse(text.contains('://') ? text : 'https://$text');
    if (uri == null ||
        uri.scheme != 'https' ||
        uri.host.isEmpty ||
        uri.userInfo.isNotEmpty ||
        uri.hasQuery ||
        uri.hasFragment) {
      _invalid('请填写公开 HTTPS 仓库或 catalog.json 地址');
    }
    if (uri.pathSegments.isNotEmpty &&
        uri.pathSegments.last == 'catalog.json') {
      return _canonicalCatalog(uri);
    }
    final seg = uri.pathSegments.where((s) => s.isNotEmpty).toList();
    if (seg.length != 2 || !{'github.com', 'gitee.com'}.contains(uri.host)) {
      _invalid('请使用完整的 HTTPS catalog.json 地址，或手动选择旧版 ZIP 同步');
    }
    final repoId = RegExp(r'^[A-Za-z0-9_.-]{1,120}$');
    if (seg.any(
      (part) => !repoId.hasMatch(part) || part == '.' || part == '..',
    )) {
      _invalid('Git 仓库地址无效');
    }
    final branch = _parts(
      source.branch.trim().isEmpty ? 'main' : source.branch.trim(),
    );
    final repo = seg[1].replaceFirst(RegExp(r'\.git$'), '');
    if (repo.isEmpty || repo == '.' || repo == '..') _invalid('Git 仓库地址无效');
    return _canonicalCatalog(
      uri.replace(
        host: uri.host == 'github.com' ? 'raw.githubusercontent.com' : uri.host,
        pathSegments: [
          seg[0],
          repo,
          if (uri.host == 'gitee.com') 'raw',
          ...branch,
          'catalog.json',
        ],
      ),
    );
  }

  Future<Uint8List> _get(http.Client client, Uri uri, int limit) async {
    final response = await client
        .send(http.Request('GET', uri)..followRedirects = false)
        .timeout(const Duration(seconds: 30));
    if (response.statusCode != 200 || (response.contentLength ?? 0) > limit) {
      await response.stream.listen(null).cancel();
      _invalid('读取书库失败（HTTP ${response.statusCode} 或文件超出限额）');
    }
    final bytes = BytesBuilder(copy: false);
    await for (final chunk in response.stream.timeout(
      const Duration(seconds: 30),
    )) {
      if (bytes.length + chunk.length > limit) _invalid('书库文件超过接收限额');
      bytes.add(chunk);
    }
    return bytes.takeBytes();
  }

  static const _maxCatalog = 4 << 20;

  List<CatalogBook> _parseCatalog(
    Uri uri, String sourceName, List<int> bytes, {Uri? deliveryUri}
  ) {
    if (bytes.length > _maxCatalog) _invalid('书库文件超过接收限额');
    final catalog = jsonDecode(utf8.decode(bytes));
    if (catalog is! Map ||
        catalog['schema'] != 1 ||
        catalog['books'] is! List ||
        (catalog['books'] as List).length > 10000) {
      _invalid('不支持的书库目录');
    }
    final ids = <String>{};
    return [
      for (final entry in catalog['books'] as List)
        _entry(uri, sourceName, entry, ids, deliveryUri: deliveryUri),
    ];
  }

  static Future<void> _writeCatalogCache(File target, Uint8List bytes) async {
    await target.parent.create(recursive: true);
    final temp = await target.parent.createTemp('.incoming-');
    try {
      final payload = File(p.join(temp.path, 'catalog.json'));
      await payload.writeAsBytes(bytes, flush: true);
      await payload.rename(target.path);
    } finally {
      try {
        await temp.delete(recursive: true);
      } on FileSystemException {
        /* best effort */
      }
    }
  }

  /// Official site's repository-relative directory is a transport, not a
  /// library identity. The existing canonical GitHub receipt/cache stays valid.
  static Uri? officialTransportUri(String text) {
    if (text.trim().isEmpty) return null;
    final uri = Uri.tryParse(text.trim());
    if (uri == null ||
        uri.scheme != 'https' ||
        uri.host.isEmpty ||
        uri.userInfo.isNotEmpty ||
        uri.hasQuery ||
        uri.hasFragment ||
        uri.pathSegments.isEmpty ||
        uri.pathSegments.last != 'catalog.json') {
      _invalid('请填写官网公开 HTTPS catalog.json 地址');
    }
    return uri;
  }

  Future<List<CatalogBook>> loadOfficial({
    required String siteCatalogUrl,
    http.Client? client,
    Directory? cacheDir,
    void Function()? onCached,
  }) async {
    final source = GitRepoSource.defaultPreset();
    final canonical = catalogUri(source);
    Uri? site;
    try {
      site = officialTransportUri(siteCatalogUrl);
    } catch (_) {
      // Saved malformed settings cannot disable direct official access.
    }
    if (site == null || site == canonical) {
      return load(source, client: client, cacheDir: cacheDir, onCached: onCached);
    }
    final transport = client ?? defaultClient ?? http.Client();
    try {
      try {
        final bytes = await _get(transport, site, _maxCatalog);
        final books = _parseCatalog(canonical, source.name, bytes, deliveryUri: site);
        if (cacheDir != null) {
          try {
            await _writeCatalogCache(
              File(p.join(cacheDir.path, '${_hash(utf8.encode(canonical.toString()))}.json')),
              bytes,
            );
          } on FileSystemException {
            /* offline cache is optional */
          }
        }
        return books;
      } catch (_) {
        // Both routes share one canonical cache, not alternate book IDs.
        return await load(source, client: transport, cacheDir: cacheDir, onCached: onCached);
      }
    } finally {
      if (client == null && defaultClient == null) transport.close();
    }
  }

  Future<List<CatalogBook>> load(
    GitRepoSource source, {
    http.Client? client,
    Directory? cacheDir,
    void Function()? onCached,
  }) async {
    final uri = catalogUri(source),
        transport = client ?? defaultClient ?? http.Client();
    // Key only by normalized origin URL: no credentials, no cross-source reuse.
    final cache = cacheDir == null
        ? null
        : File(
            p.join(cacheDir.path, '${_hash(utf8.encode(uri.toString()))}.json'),
          );
    try {
      try {
        final bytes = await _get(transport, uri, _maxCatalog);
        final books = _parseCatalog(uri, source.name, bytes);
        // Only a completely validated directory may replace the previous cache.
        if (cache != null) {
          try {
            await _writeCatalogCache(cache, bytes);
          } on FileSystemException {
            /* offline cache is optional */
          }
        }
        return books;
      } catch (_) {
        if (cache != null) {
          try {
            if (await cache.length() <= _maxCatalog) {
              final books = _parseCatalog(
                uri,
                source.name,
                await cache.readAsBytes(),
              );
              onCached?.call();
              return books;
            }
          } catch (_) {
            /* Invalid/missing cache: preserve original connection error. */
          }
        }
        rethrow;
      }
    } finally {
      if (client == null && defaultClient == null) transport.close();
    }
  }


  static const registryUrl =
      'https://raw.githubusercontent.com/jangtsorngnan/openbook-public-library/main/sources.json';
  static const _registryLimit = 64 << 10;
  static const _registryCache = 'registered-sources-v1.json';

  static List<Map<String, dynamic>> _registryRows(dynamic body, {required bool root, bool strictRootRows = false}) {
    final dynamic rows;
    if (root) {
      if (body is! Map || body['schema'] != 1 ||
          body['revision'] is! String ||
          (body['revision'] as String).length > 120 ||
          (body['revision'] as String).trim().isEmpty ||
          _parts(body['revision']).length != 1) {
        _invalid('书库登记格式无效');
      }
      rows = body['sources'];
    } else {
      rows = body;
    }
    if (rows is! List || rows.length > (root ? 31 : 32)) {
      _invalid('书库登记条目过多或格式无效');
    }
    final official = catalogUri(GitRepoSource.defaultPreset()).toString();
    final officialId = _hash(utf8.encode(official));
    final seen = <String>{};
    final accepted = <Map<String, dynamic>>[];
    final strict = root || strictRootRows;
    bool shortText(dynamic value, int max, {bool nonempty = false}) =>
        value is String && (strict ? value.runes.length : value.length) <= max &&
        (!nonempty || value.trim().isNotEmpty) &&
        !RegExp(strict ? r'[\x00-\x1f\x7f-\x9f]' : r'[\x00-\x1f\x7f]').hasMatch(value);
    for (final entry in rows) {
      if (entry is! Map || entry['id'] is! String || entry['url'] is! String ||
          !{'official','community'}.contains(entry['kind']) ||
          !shortText(entry['name'], 120, nonempty: true) ||
          (strict && utf8.encode((entry['name'] as String).trim()).length > 120)) {
        _invalid('书库登记条目无效');
      }
      final url = entry['url'] as String, id = entry['id'] as String;
      final source = GitRepoSource(id:id,name:entry['name'] as String,url:url,branch:'main',token:'');
      final uri = catalogUri(source);
      if (uri.toString() != url || id != _hash(utf8.encode(url)) || !seen.add(id)) {
        _invalid('书库登记地址或标识无效');
      }
      final builtin = id == officialId || url == official;
      if (builtin) {
        if (root || id != officialId || url != official || entry['kind'] != 'official') {
          _invalid('不得覆盖内置公版书库');
        }
        if (!strict) continue;
      }
      final status = strict ? entry['status'] : (entry['status'] ?? 'active');
      final category = strict ? entry['category'] : (entry['category'] ?? '');
      final description = strict ? entry['description'] : (entry['description'] ?? '');
      if (!{'active','disabled'}.contains(status) ||
          !shortText(category,40) || !shortText(description,160)) {
        _invalid('书库登记状态或描述无效');
      }
      if (builtin) continue;
      if (status == 'active') {
        accepted.add({'id':id,'name':entry['name'],'url':url,'kind':entry['kind'],
          'status':'active','category':category,'description':description});
      }
    }
    if (accepted.length > 31) _invalid('书库登记条目过多');
    return accepted;
  }

  static RegisteredCatalogs _registryResult(List<Map<String,dynamic>> rows, {bool stale = false}) =>
      RegisteredCatalogs([
        for (final row in rows) GitRepoSource(id:row['id'] as String,
          name:row['name'] as String,url:row['url'] as String,branch:'main',token:''),
      ],stale:stale);

  Future<({Uint8List bytes,String? mode,String? stamp})> _getRegistry(http.Client client,Uri uri) async {
    const total=Duration(seconds:10);
    final clock=Stopwatch()..start();
    final abort=Completer<void>();
    void stop(){if(!abort.isCompleted)abort.complete();}
    final deadline=Timer(total,stop);
    StreamIterator<List<int>>? iterator;
    Duration remaining(){final left=total-clock.elapsed;return left.isNegative?Duration.zero:left;}
    try{
      final request=http.AbortableRequest('GET',uri,abortTrigger:abort.future)..followRedirects=false;
      final response=await client.send(request).timeout(remaining());
      final body=StreamIterator<List<int>>(response.stream);
      iterator=body;
      if(response.statusCode!=200||(response.contentLength??0)>_registryLimit)_invalid('无法获取书库登记');
      final out=BytesBuilder(copy:false);
      while(await body.moveNext().timeout(remaining())){
        final chunk=body.current;
        if(out.length+chunk.length>_registryLimit)_invalid('书库登记超过大小上限');
        out.add(chunk);
      }
      return (bytes:out.takeBytes(),mode:response.headers['x-openbook-registry'],stamp:response.headers['x-openbook-registry-time']);
    }finally{
      deadline.cancel();stop();
      try{await iterator?.cancel().timeout(const Duration(milliseconds:200));}catch(_){/* request aborted */}
    }
  }

  /// Fixed root only: a configured HTTPS site is an optional registry authority,
  /// never a custom root URL. Its cache/builtin hint cannot suppress a live Git root.
  Future<RegisteredCatalogs> loadRegistered({
    required String siteCatalogUrl, Directory? cacheDir, http.Client? client,
  }) async {
    final transport=client ?? defaultClient ?? http.Client();
    final cache=cacheDir==null?null:File(p.join(cacheDir.path,_registryCache));
    bool validTime(dynamic at)=>at is int&&at>0&&at<=DateTime.now().millisecondsSinceEpoch;
    int? parseTime(String? text){
      if(text==null||!RegExp(r'^\d+$').hasMatch(text))return null;
      final at=int.tryParse(text);return validTime(at)?at:null;
    }
    Future<({List<Map<String,dynamic>> rows,int at})?> saved() async {
      if(cache==null)return null;
      try{
        if(await cache.length()>_registryLimit+1024)return null;
        final body=jsonDecode(await cache.readAsString());
        // Never attach the present time to a legacy or invalid cache.
        if(body is! Map||!validTime(body['at']))return null;
        return (rows:_registryRows(body,root:true),at:body['at'] as int);
      }catch(_){return null;}
    }
    Future<void> keep(List<Map<String,dynamic>> rows,int at) async {
      if(cache!=null){
        try{
          final previous=await saved();
          if(previous!=null&&at<previous.at)return;
          final bytes=Uint8List.fromList(utf8.encode(jsonEncode({'schema':1,'revision':'last-valid','at':at,'sources':rows})));
          if(bytes.length<=_registryLimit+1024)await _writeCatalogCache(cache,bytes);
        }on FileSystemException{/* cache optional */}
      }
    }
    Future<RegisteredCatalogs> fresh(List<Map<String,dynamic>> rows,{int? at}) async {
      await keep(rows,at??DateTime.now().millisecondsSinceEpoch);
      return _registryResult(rows);
    }
    ({List<Map<String,dynamic>> rows,int? at})? serverCache;
    try{
      try{
        final site=officialTransportUri(siteCatalogUrl);
        if(site!=null){
          final reply=await _getRegistry(transport,site.replace(path:'/api/public-sources'));
          final raw=jsonDecode(utf8.decode(reply.bytes));
          final rows=_registryRows(raw,root:false,strictRootRows:reply.mode=='git'||reply.mode=='cache');
          if(reply.mode=='configured'||(reply.mode==null&&raw is List&&raw.isNotEmpty)){
            return await fresh(rows);
          }
          if(reply.mode=='git'||reply.mode=='cache'){
            final at=parseTime(reply.stamp);
            serverCache=(rows:rows,at:at);
            final previous=await saved();
            // The backend may serve a recent snapshot. Its actual verification
            // time is authoritative; a read or retry never renews that time.
            if(reply.mode=='git'&&at!=null&&(previous==null||at>=previous.at)){
              return await fresh(rows,at:at);
            }
          }
        }
      }catch(_){/* configured authority unavailable; use fixed Git root */}
      try{
        final reply=await _getRegistry(transport,Uri.parse(registryUrl));
        return await fresh(_registryRows(jsonDecode(utf8.decode(reply.bytes)),root:true));
      }catch(_){/* never replace last valid registry with malformed or failed response */}
      final previous=await saved();
      final remote=serverCache;
      if(remote!=null&&(previous==null||(remote.at!=null&&remote.at!>=previous.at))){
        if(remote.at!=null)await keep(remote.rows,remote.at!);
        return _registryResult(remote.rows,stale:true);
      }
      if(previous!=null)return _registryResult(previous.rows,stale:true);
      return const RegisteredCatalogs([]);
    }finally{if(client==null&&defaultClient==null)transport.close();}
  }

  /// Expired registration permits inspection of an existing validated catalog only.
  Future<List<CatalogBook>> loadCached(GitRepoSource source,Directory cacheDir) async {
    final uri=catalogUri(source);
    final file=File(p.join(cacheDir.path,'${_hash(utf8.encode(uri.toString()))}.json'));
    if(!await file.exists()||await file.length()>_maxCatalog)_invalid('该登记源离线，尚无缓存目录');
    return _parseCatalog(uri,source.name,await file.readAsBytes());
  }

  CatalogBook _entry(
    Uri uri, String name, dynamic entry, Set<String> ids, {Uri? deliveryUri}
  ) {
    if (entry is! Map ||
        entry['id'] is! String ||
        !RegExp(r'^[a-zA-Z0-9_.-]{1,120}$').hasMatch(entry['id'] as String) ||
        entry['id'] == '.' ||
        entry['id'] == '..' ||
        !ids.add(entry['id']) ||
        entry['locator'] is! Map ||
        entry['locator']['kind'] != 'repo-relative')
      _invalid('不支持或重复的书目');
    final locator = entry['locator'] as Map;
    final manifest = locator['manifest'];
    if ((entry['path'] != null &&
            manifest != '${entry['path']}/manifest.json') ||
        (entry['bytes'] != null &&
            (entry['bytes'] is! int || entry['bytes'] < 0))) {
      _invalid('书目定位或体积无效');
    }
    final langs = [
      if (entry['source_language'] is String) '原 ${entry['source_language']}',
      if (entry['translation_languages'] is List &&
          (entry['translation_languages'] as List).isNotEmpty)
        '译 ${(entry['translation_languages'] as List).whereType<String>().join(" / ")}',
    ];
    return CatalogBook._(
      uri,
      name,
      entry['id'],
      entry['title']?.toString() ?? entry['id'],
      langs.join(' · '),
      _relative(deliveryUri ?? uri, manifest),
      _digest(locator['sha256']),
      entry['bytes'] as int?,
      entry['author'] is String ? entry['author'] : '',
      normalizeBookLanguage(entry['source_language']),
      (entry['translation_languages'] is List
          ? (entry['translation_languages'] as List)
                .map(normalizeBookLanguage)
                .whereType<String>()
                .toSet()
                .take(50)
                .toList()
          : [
              if (normalizeBookLanguage(entry['target_language'])
                  case final String lang)
                lang,
            ]),
      entry['edition_languages'] is Map && entry['edition'] is String
          ? normalizeBookLanguage((entry['edition_languages'] as Map)[entry['edition']])
          : null,
      _coverUri(deliveryUri ?? uri, entry),
      deliveryUri == null ? null : _relative(uri, manifest),
      deliveryUri == null ? null : _coverUri(uri, entry),
    );
  }

  static Uri? _coverUri(Uri catalog, Map entry) {
    try {
      final root = entry['path'], cover = entry['cover'];
      if (root is! String || cover is! String) return null;
      final pieces = _parts(cover);
      if (pieces.length < 3 || pieces[0] != '数据' || pieces[1] != '资源')
        return null;
      final extension = p.extension(pieces.last).toLowerCase();
      if (!{'.svg', '.png'}.contains(extension)) return null;
      return _relative(catalog, '$root/$cover');
    } catch (_) {
      return null;
    }
  }

  /// Lightweight display-only art, not part of the book install trust chain.
  /// Only same-catalog relative assets; no redirects, tokens, manifests or
  /// body downloads. Unsafe/missing previews fall back to our shared cover.
  Future<Uint8List?> loadCover(CatalogBook book) async {
    final uri = book.coverUri;
    if (uri == null) return null;
    final client = defaultClient ?? http.Client();
    try {
      for (final candidate in {uri, if (book.fallbackCover != null) book.fallbackCover!}) {
        final bytes = await _readCover(client, candidate);
        if (bytes != null) return bytes;
      }
      return null;
    } finally {
      if (defaultClient == null) client.close();
    }
  }

  Future<Uint8List?> _readCover(http.Client client, Uri uri) async {
    try {
      final bytes = await _get(client, uri, 256 * 1024);
      if (uri.path.toLowerCase().endsWith('.svg')) {
        if (_safeSvg(bytes)) return bytes;
        return null;
      }
      const pngSignature = [137, 80, 78, 71, 13, 10, 26, 10];
      if (bytes.length < 24 ||
          !pngSignature.asMap().entries.every(
            (entry) => bytes[entry.key] == entry.value,
          ) ||
          ascii.decode(bytes.sublist(12, 16), allowInvalid: true) != 'IHDR')
        return null;
      final header = ByteData.sublistView(bytes);
      final width = header.getUint32(16), height = header.getUint32(20);
      return width > 0 && height > 0 && width <= 2048 && height <= 2048
          ? bytes
          : null;
    } catch (_) {
      return null;
    }
  }

  static bool _safeSvg(Uint8List bytes) {
    final source = utf8.decode(bytes);
    if (RegExp(
      r'<!DOCTYPE|<!ENTITY|<\?',
      caseSensitive: false,
    ).hasMatch(source))
      return false;
    final document = XmlDocument.parse(source);
    final root = document.rootElement;
    if (root.name.local != 'svg') return false;
    final viewBox = (root.getAttribute('viewBox') ?? '')
        .trim()
        .split(RegExp(r'[ ,]+'))
        .map(double.tryParse)
        .toList();
    if (viewBox.length != 4 ||
        viewBox.any(
          (value) => value == null || !value.isFinite || value.abs() > 4096,
        ) ||
        viewBox[2]! <= 0 ||
        viewBox[3]! <= 0)
      return false;
    // Official covers may specify viewBox only; derive omitted dimensions.
    final rawWidth = root.getAttribute('width'),
        rawHeight = root.getAttribute('height');
    final width = rawWidth == null ? viewBox[2] : double.tryParse(rawWidth);
    final height = rawHeight == null ? viewBox[3] : double.tryParse(rawHeight);
    if (width == null ||
        height == null ||
        !width.isFinite ||
        !height.isFinite ||
        width <= 0 ||
        height <= 0 ||
        width > 2048 ||
        height > 2048)
      return false;
    const resources = {
      'pattern',
      'linearGradient',
      'radialGradient',
      'clipPath',
    };
    final ids = <String, XmlElement>{};
    final references = <String>{};
    const tags = {
      'svg',
      'g',
      'defs',
      'pattern',
      'rect',
      'path',
      'text',
      'tspan',
      'circle',
      'ellipse',
      'line',
      'polyline',
      'polygon',
      'linearGradient',
      'radialGradient',
      'stop',
      'clipPath',
    };
    final nodes = [
      document.rootElement,
      ...document.rootElement.descendants.whereType<XmlElement>(),
    ];
    if (nodes.length > 2000) return false;
    for (final node in nodes) {
      if (!tags.contains(node.name.local) ||
          (node != root && node.name.local == 'svg'))
        return false;
      var depth = 0;
      var inResource =
          resources.contains(node.name.local) || node.name.local == 'defs';
      for (
        XmlNode? parent = node.parent;
        parent is XmlElement;
        parent = parent.parent
      ) {
        if (++depth > 24) return false;
        if (resources.contains(parent.name.local) ||
            parent.name.local == 'defs')
          inResource = true;
      }
      final id = node.getAttribute('id');
      if (id != null) {
        if (ids.containsKey(id)) return false;
        ids[id] = node;
      }
      for (final attr in node.attributes) {
        final key = attr.name.qualified.toLowerCase(), value = attr.value;
        if (key.startsWith('xmlns')) {
          if (key != 'xmlns' || value != 'http://www.w3.org/2000/svg')
            return false;
          continue;
        }
        if (key.startsWith('on') ||
            key.contains('href') ||
            key == 'style' ||
            key.contains(':'))
          return false;
        if (RegExp(
          r'<|https?:|javascript:|data:',
          caseSensitive: false,
        ).hasMatch(value))
          return false;
        if (value.toLowerCase().contains('url(')) {
          // Resource definitions cannot refer to any other definition; this
          // rules out recursive patterns/gradients while allowing ordinary art.
          final reference = RegExp(r'^url\(#([A-Za-z0-9_.-]+)\)$')
              .firstMatch(value);
          if (inResource || reference == null) return false;
          references.add(reference.group(1)!);
        }
      }
    }
    return references.every(
      (id) => ids.containsKey(id) && resources.contains(ids[id]!.name.local),
    );
  }

  static bool needsUpdate(Directory dir, CatalogBook book) {
    final data = receipt(dir);
    return data != null && data['manifestDigest'] != book.digest;
  }

  static Map? receipt(Directory book) {
    try {
      final data = jsonDecode(
        File(p.join(book.path, _receipt)).readAsStringSync(),
      );
      if (data is Map &&
          data['id'] is String &&
          data['catalog'] is String &&
          data['sourceName'] is String &&
          data['files'] is Map &&
          localId(Uri.parse(data['catalog']), data['id']) ==
              p.basename(book.path))
        return data;
    } catch (_) {
      /* Unowned or damaged copies may be read, but not overwritten. */
    }
    return null;
  }

  static String? sourceLabel(Directory book) {
    final data = receipt(book);
    return data == null ? null : data['sourceName'] as String;
  }

  static Future<void> _requireClean(Directory dir) async {
    final data = receipt(dir);
    if (data == null) _invalid('无法确认副本来源，已保留本地文件');
    final remaining = Map<String, dynamic>.from(data['files'] as Map);
    await for (final entity in dir.list(recursive: true, followLinks: false)) {
      final rel = p.split(p.relative(entity.path, from: dir.path)).join('/');
      if (entity is Directory || (rel == _receipt && entity is File)) continue;
      if (entity is! File ||
          !remaining.containsKey(rel) ||
          (await sha256.bind(entity.openRead()).first).toString() !=
              remaining.remove(rel)) {
        _invalid('本书有本地修改，已保留原样；请先备份修改');
      }
    }
    if (remaining.isNotEmpty) _invalid('本书有本地修改，已保留原样；请先备份修改');
  }

  // Restore an interrupted last-step swap before scanning the offline shelf.
  static Future<void> recover(Directory booksDir) async {
    final root = copies(booksDir);
    if (!root.existsSync()) return;
    for (final dir in root.listSync(followLinks: false)) {
      if (dir is! Directory) continue;
      if (p.basename(dir.path).startsWith('.incoming-') && _busy.isEmpty) {
        await dir.delete(recursive: true);
        continue;
      }
      final match = RegExp(r'^\.previous-(r[a-f0-9]{64})$')
          .firstMatch(p.basename(dir.path));
      if (match == null) continue;
      final target = Directory(p.join(root.path, match.group(1)!));
      if (_busy.contains(target.path)) continue;
      if (!target.existsSync()) {
        await dir.rename(target.path);
      } else if (receipt(target) != null) {
        await dir.delete(recursive: true);
      }
    }
  }

  Future<Uint8List> _getVerified(
    http.Client client, Uri primary, Uri? fallback, int limit, String digest,
  ) async {
    Future<Uint8List> read(Uri uri) async {
      final bytes = await _get(client, uri, limit);
      if (_hash(bytes) != digest) _invalid('书籍文件校验未通过，原有副本不变');
      return bytes;
    }
    try {
      return await read(primary);
    } catch (_) {
      if (fallback == null || fallback == primary) rethrow;
      return read(fallback);
    }
  }

  Future<void> install(
    CatalogBook book, {
    required Directory booksDir,
    http.Client? client,
  }) async {
    final root = copies(booksDir),
        target = Directory(p.join(root.path, book.localId));
    if (!_busy.add(target.path)) _invalid('本书正在处理');
    final transport = client ?? defaultClient ?? http.Client();
    Directory? temp;
    try {
      await root.create(recursive: true);
      final raw = await _getVerified(
        transport, book.manifest, book.fallbackManifest, 1 << 20, book.digest,
      );
      final data = jsonDecode(utf8.decode(raw));
      if (data is! Map ||
          data['schema'] != 1 ||
          data['id'] != book.id ||
          data['files'] is! List ||
          (data['files'] as List).length > _maxFiles)
        _invalid('单书清单无效');
      var total = 0;
      final files = <String, ({int bytes, String digest})>{}, seen = <String>{};
      for (final item in data['files'] as List) {
        if (item is! Map || item['bytes'] is! int) _invalid('单书文件信息无效');
        final path = _parts(item['path']).join('/'),
            size = item['bytes'] as int;
        if (!path.startsWith('数据/') ||
            size < 0 ||
            size > _maxFile ||
            (total += size) > _maxBook ||
            !seen.add(path.toLowerCase()))
          _invalid('书籍大小超限或路径重复');
        files[path] = (bytes: size, digest: _digest(item['sha256']));
      }
      if (files.isEmpty ||
          (data['bytes'] != null && data['bytes'] != total) ||
          (book.bytes != null && book.bytes != total)) {
        _invalid('单书清单体积不符');
      }
      if (await target.exists()) await _requireClean(target);
      temp = await root.createTemp('.incoming-');
      for (final entry in files.entries) {
        final payload = await _getVerified(
          transport,
          _relative(book.manifest, entry.key),
          book.fallbackManifest == null
              ? null
              : _relative(book.fallbackManifest!, entry.key),
          entry.value.bytes,
          entry.value.digest,
        );
        if (payload.length != entry.value.bytes ||
            _hash(payload) != entry.value.digest) {
          _invalid('书籍文件校验未通过，原有副本不变');
        }
        final file = File(p.joinAll([temp.path, ...entry.key.split('/')]));
        await file.parent.create(recursive: true);
        await file.create(exclusive: true);
        await file.writeAsBytes(payload, flush: true);
      }
      await validateBook(temp, data, files.keys);
      await File(p.join(temp.path, _receipt)).writeAsString(
        jsonEncode({
          'catalog': book.catalog.toString(),
          'id': book.id,
          'sourceName': book.sourceName,
          'manifestDigest': book.digest,
          'files': {for (final e in files.entries) e.key: e.value.digest},
        }),
        flush: true,
      );
      Directory? backup;
      if (await target.exists()) {
        // Recheck just before the swap: editing may have happened during download.
        await _requireClean(target);
        backup = await target.rename(
          p.join(root.path, '.previous-${book.localId}'),
        );
      }
      try {
        await temp.rename(target.path);
        temp = null;
      } catch (_) {
        if (backup != null) await backup.rename(target.path);
        rethrow;
      }
      if (backup != null) await backup.delete(recursive: true);
    } finally {
      try {
        if (temp != null && await temp.exists())
          await temp.delete(recursive: true);
      } finally {
        if (client == null && defaultClient == null) transport.close();
        _busy.remove(target.path);
      }
    }
  }

  static Future<void> validateBook(
    Directory book,
    Map manifest,
    Iterable<String> files,
  ) async {
    const parser = OpenBookParser();
    final summary = parser.parseBookSummary(book);
    if (summary == null) _invalid('未发现可阅读的原文章节');
    final chapters = summary.chapterIds.toSet();
    final expected = manifest['chapters'];
    if (expected != null &&
        (expected is! List ||
            expected.length != chapters.length ||
            expected.toSet().length != chapters.length ||
            !chapters.containsAll(expected))) {
      _invalid('下载的原文章节与清单不符');
    }
    final edition = manifest['edition'];
    if (edition != null &&
        summary.editions.isNotEmpty &&
        !summary.editions.contains(edition)) {
      _invalid('清单指定的译本不存在');
    }
    final paths = files.toSet();
    try {
      for (final chapter in chapters) {
        if (!paths.contains('数据/原文/$chapter.json')) {
          _invalid('清单缺少可读取的原文章节文件');
        }
        final parsed = parser.loadChapter(summary, chapter);
        final readable = parsed.blocks.any((block) {
          if (block.kind == BlockKind.gap) return false;
          if (block.kind == BlockKind.figure) {
            return parser.resolveAssetFile(book.path, block.asset) != null;
          }
          return block.sourceText.trim().isNotEmpty;
        });
        if (!readable) _invalid('原文没有可读内容');
      }
      for (final path in paths.where((file) => file.endsWith('.json'))) {
        final parts = path.split('/');
        final chapter = p.basenameWithoutExtension(path);
        final isChapter = ((parts.length == 3 && parts[1] == '原文') || nestedEditionPath(parts)) && chapters.contains(chapter);
        if (isChapter && parts[1] == '原文') continue;
        final content = jsonDecode(
          await File(p.join(book.path, path)).readAsString(),
        );
        if (isChapter &&
            summary.editions.contains(parts[parts.length - 2]) &&
            (content is! Map ||
                content.values.any((value) => value is! String))) {
          _invalid('译文章节格式无效');
        }
      }
    } on FormatException {
      _invalid('书稿 JSON 格式无效');
    } on TypeError {
      _invalid('书稿章节格式无效');
    }
  }

  Future<void> remove(Directory book, {required Directory booksDir}) async {
    if (p.normalize(book.parent.path) != p.normalize(copies(booksDir).path))
      _invalid('只能移除已下载的书籍副本');
    if (!_busy.add(book.path)) _invalid('本书正在处理');
    try {
      if (!await book.exists()) return;
      await _requireClean(book);
      await book.delete(recursive: true);
    } finally {
      _busy.remove(book.path);
    }
  }
}

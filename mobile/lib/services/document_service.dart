import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:archive/archive.dart';
import 'package:file_picker/file_picker.dart';
import 'package:flutter/services.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';
import 'package:pdf/pdf.dart' as pdf_core;
import 'package:pdf/widgets.dart' as pw;
import 'package:share_plus/share_plus.dart';
import 'package:pdfrx/pdfrx.dart' as pdf_reader;
import 'package:xml/xml.dart';

import '../models/ai_config.dart';

class DocumentServiceException implements Exception {
  const DocumentServiceException(this.message);

  final String message;

  @override
  String toString() => message;
}

/// 跨平台文档读取（.docx / .pdf / .txt / .md，单文件 <= 15 MiB）与真实文件制作导出（.md / .docx / .pdf）。
class DocumentService {
  const DocumentService({this.exportDirOverride});

  static const int kMaxAttachmentBytes = 15 * 1024 * 1024;
  static const List<String> supportedExtensions = <String>[
    'docx',
    'pdf',
    'txt',
    'md',
  ];

  final Directory? exportDirOverride;

  /// 检查当前设备操作系统是否具备可直接嵌入 PDF 的系统 CJK 字体。
  Future<bool> hasSystemCjkFont() async {
    return (await _tryLoadSystemCjkFont()) != null;
  }

  /// 唤起系统文件选择器读取 `.docx` / `.pdf` / `.txt` / `.md` 文件。
  Future<List<UserDocumentAttachment>> pickAndExtractDocuments() async {
    final picked = await FilePicker.pickFiles(
      type: FileType.custom,
      allowedExtensions: supportedExtensions,
    );
    if (picked.isEmpty) return const <UserDocumentAttachment>[];

    final results = <UserDocumentAttachment>[];
    for (final file in picked) {
      final knownLength = await file.length();
      if (knownLength != null && knownLength > kMaxAttachmentBytes) {
        throw DocumentServiceException('文件「${file.name}」超过 15 MiB 上限，请精简后再上传');
      }
      final bytes = await file.readAsBytes();
      results.add(
        await extractDocumentFromBytes(fileName: file.name, bytes: bytes),
      );
    }
    return results;
  }

  /// 从本地文件读取并提取纯文本。
  Future<UserDocumentAttachment> extractDocumentFromFile(File file) async {
    if (!file.existsSync()) {
      throw DocumentServiceException('文件不存在：${file.path}');
    }
    final size = await file.length();
    if (size > kMaxAttachmentBytes) {
      throw DocumentServiceException(
        '文件「${p.basename(file.path)}」超过 15 MiB 上限',
      );
    }
    final bytes = await file.readAsBytes();
    return extractDocumentFromBytes(
      fileName: p.basename(file.path),
      bytes: bytes,
    );
  }

  /// 纯 Dart 从字节数组解析 `.docx` / `.pdf` / `.txt` / `.md` 文本。
  Future<UserDocumentAttachment> extractDocumentFromBytes({
    required String fileName,
    required Uint8List bytes,
  }) async {
    if (bytes.length > kMaxAttachmentBytes) {
      throw DocumentServiceException('文件「$fileName」大小超出 15 MiB 限制');
    }
    if (bytes.isEmpty) {
      throw DocumentServiceException('文件「$fileName」内容为空');
    }

    final ext = p.extension(fileName).toLowerCase().replaceFirst('.', '');
    String text;
    switch (ext) {
      case 'txt':
      case 'md':
      case 'markdown':
        text = utf8.decode(bytes, allowMalformed: true).trim();
        break;
      case 'docx':
        text = extractDocxText(bytes);
        break;
      case 'pdf':
        text = await extractPdfText(bytes);
        break;
      default:
        throw DocumentServiceException(
          '不支持的文件格式 .$ext（仅支持 .docx / .pdf / .txt / .md）',
        );
    }

    if (text.trim().isEmpty) {
      throw DocumentServiceException('未能从「$fileName」提取出可读文本（可能为纯扫描图片）');
    }

    return UserDocumentAttachment(
      id: 'att_${DateTime.now().microsecondsSinceEpoch}_${fileName.hashCode.abs()}',
      fileName: fileName,
      extension: ext,
      sizeBytes: bytes.length,
      extractedText: text,
    );
  }

  /// 纯 Dart `archive` + `xml` 解析 `.docx`（保留标题、正文、列表与表格内容）。
  String extractDocxText(Uint8List bytes) {
    Archive archive;
    try {
      archive = ZipDecoder().decodeBytes(bytes);
    } catch (e) {
      throw DocumentServiceException('无法解析 .docx 压缩包：$e');
    }

    // Check the expanded sizes before accessing any lazily decompressed entry.
    const maxExpandedBytes = 64 * 1024 * 1024;
    const maxDocumentXmlBytes = 8 * 1024 * 1024;
    int totalBytes = 0;
    ArchiveFile? docXmlFile;
    for (final file in archive.files) {
      totalBytes += file.size;
      if (file.size < 0 || totalBytes > maxExpandedBytes) {
        throw const DocumentServiceException('.docx 解压后超过 64 MiB 上限');
      }
      if (file.name.replaceAll('\\', '/').toLowerCase() ==
          'word/document.xml') {
        if (file.size > maxDocumentXmlBytes) {
          throw const DocumentServiceException('.docx 正文 XML 超过 8 MiB 上限');
        }
        docXmlFile = file;
      }
    }
    if (docXmlFile == null) {
      throw const DocumentServiceException('.docx 缺少 word/document.xml 正文');
    }

    final content = docXmlFile.content as List<int>;
    if (content.length > maxDocumentXmlBytes) {
      throw const DocumentServiceException('.docx 正文 XML 超过 8 MiB 上限');
    }
    final xmlStr = utf8.decode(content, allowMalformed: true);
    final document = XmlDocument.parse(xmlStr);
    final body =
        document.findAllElements('body', namespaceUri: '*').firstOrNull ??
        document.rootElement;

    final lines = <String>[];
    for (final child in body.childElements) {
      final local = child.name.local;
      if (local == 'p') {
        final line = _extractParagraphXmlText(child);
        if (line.isNotEmpty) lines.add(line);
      } else if (local == 'tbl') {
        for (final row in child.findElements('tr', namespaceUri: '*')) {
          final cells = <String>[];
          for (final cell in row.findElements('tc', namespaceUri: '*')) {
            final cellParas = cell
                .findElements('p', namespaceUri: '*')
                .map(_extractParagraphXmlText)
                .where((s) => s.isNotEmpty)
                .join(' ');
            cells.add(cellParas.trim());
          }
          final rowLine = cells.where((c) => c.isNotEmpty).join(' | ');
          if (rowLine.isNotEmpty) lines.add(rowLine);
        }
      }
    }
    return lines.join('\n\n').trim();
  }

  String _extractParagraphXmlText(XmlElement paragraph) {
    final buf = StringBuffer();
    for (final node in paragraph.descendants) {
      if (node is XmlElement) {
        final local = node.name.local;
        if (local == 't') {
          buf.write(node.innerText);
        } else if (local == 'tab') {
          buf.write('\t');
        } else if (local == 'br' || local == 'cr') {
          buf.write('\n');
        }
      }
    }
    return buf.toString().trim();
  }

  /// 纯 Dart 提取 `.pdf` 中英文正文。
  Future<String> extractPdfText(Uint8List bytes) async {
    pdf_reader.PdfDocument? document;
    try {
      await pdf_reader.pdfrxFlutterInitialize();
      document = await pdf_reader.PdfDocument.openData(bytes);
      final text = StringBuffer();
      const maxChars = 60000;
      for (final page in document.pages.take(500)) {
        final content = (await page.loadText())?.fullText ?? '';
        final remaining = maxChars - text.length;
        if (remaining <= 0) break;
        text.write(
          content.length > remaining
              ? content.substring(0, remaining)
              : content,
        );
        if (text.length < maxChars) text.writeln();
      }
      final extracted = text.toString().replaceAll('\r\n', '\n').trim();
      if (extracted.isNotEmpty &&
          (document.pages.length > 500 || text.length >= maxChars)) {
        return '$extracted\n\n[PDF 文本已截取至前 500 页或 60000 字符]';
      }
      return extracted;
    } catch (e) {
      throw DocumentServiceException('解析 .pdf 文本失败：$e');
    } finally {
      await document?.dispose();
    }
  }

  /// 制作真实 `.md` / `.docx` / `.pdf` 文件并写入应用文档导出目录。
  Future<ExportedDocumentFile> createExportedFile({
    required String filename,
    required String format,
    required String title,
    required String markdownContent,
  }) async {
    final fmt = format.trim().toLowerCase().replaceFirst('.', '');
    if (fmt != 'md' && fmt != 'docx' && fmt != 'pdf') {
      throw DocumentServiceException('不支持的导出格式：$format（仅支持 md / docx / pdf）');
    }

    final exportDir = await _resolveExportDir();
    final safeBase = _sanitizeFileStem(
      filename.trim().isEmpty ? title : filename.trim(),
    );
    final finalName = '$safeBase.$fmt';
    final outFile = File(p.join(exportDir.path, finalName));

    late Uint8List payloadBytes;
    switch (fmt) {
      case 'md':
        payloadBytes = Uint8List.fromList(
          utf8.encode(_buildMarkdownDocument(title, markdownContent)),
        );
        break;
      case 'docx':
        payloadBytes = buildDocxBytes(
          title: title,
          markdownContent: markdownContent,
        );
        break;
      case 'pdf':
        payloadBytes = await buildPdfBytes(
          title: title,
          markdownContent: markdownContent,
        );
        break;
    }

    await outFile.writeAsBytes(payloadBytes, flush: true);
    return ExportedDocumentFile(
      filePath: outFile.path,
      fileName: finalName,
      format: fmt,
      title: title.trim().isEmpty ? safeBase : title.trim(),
      sizeBytes: payloadBytes.length,
    );
  }

  /// 纯 Dart 生成规范 OOXML `.docx` ZIP（含中文标题、正文、引用与列表）。
  Uint8List buildDocxBytes({
    required String title,
    required String markdownContent,
  }) {
    final blocks = _parseMarkdownBlocks(title, markdownContent);
    final bodyXml = StringBuffer();

    for (final block in blocks) {
      final escaped = _escapeXml(block.text);
      switch (block.type) {
        case _MdBlockType.h1:
          bodyXml.writeln(
            '<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr>'
            '<w:r><w:rPr><w:b/><w:sz w:val="36"/></w:rPr>'
            '<w:t xml:space="preserve">$escaped</w:t></w:r></w:p>',
          );
          break;
        case _MdBlockType.h2:
          bodyXml.writeln(
            '<w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr>'
            '<w:r><w:rPr><w:b/><w:sz w:val="28"/></w:rPr>'
            '<w:t xml:space="preserve">$escaped</w:t></w:r></w:p>',
          );
          break;
        case _MdBlockType.h3:
          bodyXml.writeln(
            '<w:p><w:pPr><w:pStyle w:val="Heading3"/></w:pPr>'
            '<w:r><w:rPr><w:b/><w:sz w:val="24"/></w:rPr>'
            '<w:t xml:space="preserve">$escaped</w:t></w:r></w:p>',
          );
          break;
        case _MdBlockType.quote:
          bodyXml.writeln(
            '<w:p><w:pPr><w:pStyle w:val="Quote"/>'
            '<w:ind w:left="480"/></w:pPr>'
            '<w:r><w:rPr><w:i/></w:rPr>'
            '<w:t xml:space="preserve">$escaped</w:t></w:r></w:p>',
          );
          break;
        case _MdBlockType.listItem:
          bodyXml.writeln(
            '<w:p><w:pPr><w:ind w:left="360"/></w:pPr>'
            '<w:r><w:t xml:space="preserve">• $escaped</w:t></w:r></w:p>',
          );
          break;
        case _MdBlockType.paragraph:
          bodyXml.writeln(
            '<w:p><w:r><w:t xml:space="preserve">$escaped</w:t></w:r></w:p>',
          );
          break;
      }
    }

    const contentTypesXml =
        '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
</Types>''';

    const rootRelsXml =
        '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>''';

    const docRelsXml =
        '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>''';

    const stylesXml = '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
    <w:name w:val="Normal"/>
    <w:rPr><w:rFonts w:eastAsia="Noto Sans CJK SC" w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="22"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading1">
    <w:name w:val="heading 1"/><w:basedOn w:val="Normal"/>
    <w:rPr><w:b/><w:sz w:val="36"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading2">
    <w:name w:val="heading 2"/><w:basedOn w:val="Normal"/>
    <w:rPr><w:b/><w:sz w:val="28"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading3">
    <w:name w:val="heading 3"/><w:basedOn w:val="Normal"/>
    <w:rPr><w:b/><w:sz w:val="24"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Quote">
    <w:name w:val="Quote"/><w:basedOn w:val="Normal"/>
    <w:pPr><w:ind w:left="480"/></w:pPr>
    <w:rPr><w:i/></w:rPr>
  </w:style>
</w:styles>''';

    final documentXml =
        '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
$bodyXml
    <w:sectPr>
      <w:pgSz w:w="11906" w:h="16838"/>
      <w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/>
    </w:sectPr>
  </w:body>
</w:document>''';

    final archive = Archive();
    void addXml(String path, String content) {
      final data = utf8.encode(content);
      archive.addFile(ArchiveFile(path, data.length, data));
    }

    addXml('[Content_Types].xml', contentTypesXml);
    addXml('_rels/.rels', rootRelsXml);
    addXml('word/_rels/document.xml.rels', docRelsXml);
    addXml('word/styles.xml', stylesXml);
    addXml('word/document.xml', documentXml);

    return Uint8List.fromList(ZipEncoder().encode(archive));
  }

  /// 生成支持中文排版的真实 `.pdf` 文件（按需加载系统 CJK 字体，缺失时优雅降级不崩溃）。
  Future<Uint8List> buildPdfBytes({
    required String title,
    required String markdownContent,
  }) async {
    final cjkFont = await _tryLoadSystemCjkFont();
    final hasCjk = cjkFont != null;
    final baseFont = cjkFont ?? pw.Font.helvetica();
    final boldFont = cjkFont ?? pw.Font.helveticaBold();

    String safeText(String input) {
      if (hasCjk) return input;
      // Graceful ASCII fallback only when zero CJK font exists on host OS.
      return input.replaceAll(RegExp(r'[^\x20-\x7E\n\t]'), ' ');
    }

    final blocks = _parseMarkdownBlocks(title, markdownContent);
    final doc = pw.Document(title: safeText(title), author: 'OpenBook Mobile');

    doc.addPage(
      pw.MultiPage(
        pageFormat: pdf_core.PdfPageFormat.a4,
        margin: const pw.EdgeInsets.all(42),
        theme: pw.ThemeData.withFont(base: baseFont, bold: boldFont),
        footer: (context) => pw.Container(
          alignment: pw.Alignment.centerRight,
          margin: const pw.EdgeInsets.only(top: 12),
          child: pw.Text(
            'OpenBook · ${context.pageNumber} / ${context.pagesCount}',
            style: pw.TextStyle(
              font: baseFont,
              fontSize: 9,
              color: pdf_core.PdfColors.grey700,
            ),
          ),
        ),
        build: (context) {
          final widgets = <pw.Widget>[];
          for (final block in blocks) {
            final text = safeText(block.text);
            if (text.trim().isEmpty) continue;
            switch (block.type) {
              case _MdBlockType.h1:
                widgets.add(
                  pw.Padding(
                    padding: const pw.EdgeInsets.only(top: 6, bottom: 10),
                    child: pw.Text(
                      text,
                      style: pw.TextStyle(
                        font: boldFont,
                        fontSize: 20,
                        fontWeight: pw.FontWeight.bold,
                      ),
                    ),
                  ),
                );
                widgets.add(pw.Divider(color: pdf_core.PdfColors.grey500));
                break;
              case _MdBlockType.h2:
                widgets.add(
                  pw.Padding(
                    padding: const pw.EdgeInsets.only(top: 12, bottom: 6),
                    child: pw.Text(
                      text,
                      style: pw.TextStyle(
                        font: boldFont,
                        fontSize: 15,
                        fontWeight: pw.FontWeight.bold,
                      ),
                    ),
                  ),
                );
                break;
              case _MdBlockType.h3:
                widgets.add(
                  pw.Padding(
                    padding: const pw.EdgeInsets.only(top: 8, bottom: 4),
                    child: pw.Text(
                      text,
                      style: pw.TextStyle(
                        font: boldFont,
                        fontSize: 13,
                        fontWeight: pw.FontWeight.bold,
                      ),
                    ),
                  ),
                );
                break;
              case _MdBlockType.quote:
                widgets.add(
                  pw.Container(
                    margin: const pw.EdgeInsets.symmetric(vertical: 5),
                    padding: const pw.EdgeInsets.only(
                      left: 10,
                      top: 3,
                      bottom: 3,
                    ),
                    decoration: const pw.BoxDecoration(
                      border: pw.Border(
                        left: pw.BorderSide(
                          color: pdf_core.PdfColors.grey700,
                          width: 2,
                        ),
                      ),
                    ),
                    child: pw.Text(
                      text,
                      style: pw.TextStyle(
                        font: baseFont,
                        fontSize: 10.5,
                        lineSpacing: 3.5,
                        color: pdf_core.PdfColors.grey800,
                      ),
                    ),
                  ),
                );
                break;
              case _MdBlockType.listItem:
                widgets.add(
                  pw.Padding(
                    padding: const pw.EdgeInsets.only(left: 10, bottom: 4),
                    child: pw.Text(
                      '• $text',
                      style: pw.TextStyle(
                        font: baseFont,
                        fontSize: 11,
                        lineSpacing: 4,
                      ),
                    ),
                  ),
                );
                break;
              case _MdBlockType.paragraph:
                widgets.add(
                  pw.Padding(
                    padding: const pw.EdgeInsets.only(bottom: 7),
                    child: pw.Text(
                      text,
                      style: pw.TextStyle(
                        font: baseFont,
                        fontSize: 11,
                        lineSpacing: 4.5,
                      ),
                    ),
                  ),
                );
                break;
            }
          }
          return widgets;
        },
      ),
    );

    return Uint8List.fromList(await doc.save());
  }

  /// 调用系统原生分享面板导出/分享已生成的文件（Android & iOS 原生支持，含 iPad popover 安全定位）。
  Future<void> shareExportedFile(
    ExportedDocumentFile exported, {
    Rect? sharePositionOrigin,
  }) async {
    try {
      await SharePlus.instance.share(
        ShareParams(
          files: <XFile>[XFile(exported.filePath)],
          subject: exported.title,
          text: exported.fileName,
          sharePositionOrigin:
              sharePositionOrigin ?? const Rect.fromLTWH(0, 0, 1, 1),
        ),
      );
    } on MissingPluginException {
      // Safe fallback in headless tests.
    }
  }

  Future<Directory> _resolveExportDir() async {
    if (exportDirOverride != null) {
      if (!exportDirOverride!.existsSync()) {
        await exportDirOverride!.create(recursive: true);
      }
      return exportDirOverride!;
    }
    final docs = await getApplicationDocumentsDirectory();
    final dir = Directory(p.join(docs.path, 'openbook_exports'));
    if (!dir.existsSync()) {
      await dir.create(recursive: true);
    }
    return dir;
  }

  /// 尝试按需加载设备系统自带 CJK 字体（不将数十 MB 字体打包进安装包，保持体积轻量）。
  Future<pw.Font?> _tryLoadSystemCjkFont() async {
    const candidates = <String>[
      // Android system CJK TTF/OTF/TTC fonts
      '/system/fonts/DroidSansFallback.ttf',
      '/system/fonts/NotoSansSC-Regular.otf',
      '/system/fonts/NotoSansHans-Regular.otf',
      '/system/fonts/NotoSansCJK-Regular.ttc',
      // Windows fonts (desktop & test environments)
      r'C:\Windows\Fonts\Deng.ttf',
      r'C:\Windows\Fonts\simhei.ttf',
      r'C:\Windows\Fonts\simfang.ttf',
      // macOS / iOS / Linux CJK fonts
      '/System/Library/Fonts/STHeiti Light.ttc',
      '/System/Library/Fonts/LanguageSupport/PingFang.ttc',
      '/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc',
      '/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc',
      '/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc',
      '/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf',
    ];

    for (final fontPath in candidates) {
      final file = File(fontPath);
      if (!file.existsSync()) continue;
      try {
        final raw = await file.readAsBytes();
        if (raw.length < 16) continue;
        final lower = fontPath.toLowerCase();
        if (lower.endsWith('.ttf') || lower.endsWith('.otf')) {
          return pw.Font.ttf(ByteData.sublistView(raw));
        }
        if (lower.endsWith('.ttc')) {
          final extracted = _extractFirstTtfFromTtc(raw);
          if (extracted != null) {
            return pw.Font.ttf(ByteData.sublistView(extracted));
          }
        }
      } catch (_) {
        // Try next available system font candidate.
      }
    }
    return null;
  }

  /// 从 OpenType/TrueType Collection (`.ttc`) 中提取首个独立 `.ttf` 字体表以供 `pdf` 包渲染中文。
  Uint8List? _extractFirstTtfFromTtc(Uint8List ttc) {
    if (ttc.length < 16) return null;
    final view = ByteData.sublistView(ttc);
    if (ttc[0] != 0x74 || ttc[1] != 0x74 || ttc[2] != 0x63 || ttc[3] != 0x66) {
      return null;
    }
    final numFonts = view.getUint32(8, Endian.big);
    if (numFonts == 0 || ttc.length < 16) return null;
    final firstFontOffset = view.getUint32(12, Endian.big);
    if (firstFontOffset + 12 > ttc.length) return null;

    final sfntVersion = view.getUint32(firstFontOffset, Endian.big);
    if (sfntVersion != 0x00010000 && sfntVersion != 0x74727565) {
      return null;
    }

    final numTables = view.getUint16(firstFontOffset + 4, Endian.big);
    final dirEnd = firstFontOffset + 12 + numTables * 16;
    if (numTables == 0 || dirEnd > ttc.length) return null;

    final headerSize = 12 + numTables * 16;
    var totalOutSize = headerSize;
    final tableInfos = <({int tag, int checksum, int srcOffset, int length})>[];
    for (var i = 0; i < numTables; i++) {
      final entryOffset = firstFontOffset + 12 + i * 16;
      final tag = view.getUint32(entryOffset, Endian.big);
      final checksum = view.getUint32(entryOffset + 4, Endian.big);
      final srcOffset = view.getUint32(entryOffset + 8, Endian.big);
      final length = view.getUint32(entryOffset + 12, Endian.big);
      if (srcOffset + length > ttc.length) return null;
      tableInfos.add((
        tag: tag,
        checksum: checksum,
        srcOffset: srcOffset,
        length: length,
      ));
      totalOutSize += (length + 3) & ~3;
    }

    final out = Uint8List(totalOutSize);
    final outView = ByteData.sublistView(out);
    out.setRange(0, 12, ttc, firstFontOffset);

    var writeCursor = headerSize;
    for (var i = 0; i < numTables; i++) {
      final info = tableInfos[i];
      final recOffset = 12 + i * 16;
      outView.setUint32(recOffset, info.tag, Endian.big);
      outView.setUint32(recOffset + 4, info.checksum, Endian.big);
      outView.setUint32(recOffset + 8, writeCursor, Endian.big);
      outView.setUint32(recOffset + 12, info.length, Endian.big);
      out.setRange(writeCursor, writeCursor + info.length, ttc, info.srcOffset);
      writeCursor += (info.length + 3) & ~3;
    }
    return out;
  }

  String _buildMarkdownDocument(String title, String markdownContent) {
    final trimmedBody = markdownContent.trim();
    final trimmedTitle = title.trim();
    if (trimmedTitle.isNotEmpty && !trimmedBody.startsWith('# ')) {
      return '# $trimmedTitle\n\n$trimmedBody\n';
    }
    return '$trimmedBody\n';
  }

  List<_MdBlock> _parseMarkdownBlocks(String title, String markdown) {
    final blocks = <_MdBlock>[];
    final lines = markdown.replaceAll('\r\n', '\n').split('\n');
    final trimmedTitle = title.trim();
    final bodyHasH1 = lines.any((l) => l.trimLeft().startsWith('# '));
    if (trimmedTitle.isNotEmpty && !bodyHasH1) {
      blocks.add(_MdBlock(_MdBlockType.h1, trimmedTitle));
    }

    final paraBuffer = <String>[];
    void flushPara() {
      if (paraBuffer.isEmpty) return;
      final joined = paraBuffer.join(' ').trim();
      if (joined.isNotEmpty) {
        blocks.add(
          _MdBlock(_MdBlockType.paragraph, _stripInlineMarkdown(joined)),
        );
      }
      paraBuffer.clear();
    }

    for (final rawLine in lines) {
      final line = rawLine.trim();
      if (line.isEmpty) {
        flushPara();
        continue;
      }
      if (line.startsWith('### ')) {
        flushPara();
        blocks.add(
          _MdBlock(
            _MdBlockType.h3,
            _stripInlineMarkdown(line.substring(4).trim()),
          ),
        );
      } else if (line.startsWith('## ')) {
        flushPara();
        blocks.add(
          _MdBlock(
            _MdBlockType.h2,
            _stripInlineMarkdown(line.substring(3).trim()),
          ),
        );
      } else if (line.startsWith('# ')) {
        flushPara();
        blocks.add(
          _MdBlock(
            _MdBlockType.h1,
            _stripInlineMarkdown(line.substring(2).trim()),
          ),
        );
      } else if (line.startsWith('> ')) {
        flushPara();
        blocks.add(
          _MdBlock(
            _MdBlockType.quote,
            _stripInlineMarkdown(line.substring(2).trim()),
          ),
        );
      } else if (RegExp(r'^([-*+]|\d+\.)\s+').hasMatch(line)) {
        flushPara();
        final itemText = line
            .replaceFirst(RegExp(r'^([-*+]|\d+\.)\s+'), '')
            .trim();
        blocks.add(
          _MdBlock(_MdBlockType.listItem, _stripInlineMarkdown(itemText)),
        );
      } else {
        paraBuffer.add(line);
      }
    }
    flushPara();
    return blocks;
  }

  String _stripInlineMarkdown(String text) {
    return text
        .replaceAll(RegExp(r'\*\*(.+?)\*\*'), r'$1')
        .replaceAll(RegExp(r'__(.+?)__'), r'$1')
        .replaceAll(RegExp(r'`([^`]+)`'), r'$1');
  }

  String _escapeXml(String input) {
    return input
        .replaceAll('&', '&amp;')
        .replaceAll('<', '&lt;')
        .replaceAll('>', '&gt;')
        .replaceAll('"', '&quot;')
        .replaceAll("'", '&apos;');
  }

  String _sanitizeFileStem(String raw) {
    var stem = raw.trim();
    stem = stem.replaceAll(
      RegExp(r'\.(md|docx|pdf)$', caseSensitive: false),
      '',
    );
    stem = stem.replaceAll(RegExp(r'[<>:"/\\|?*\x00-\x1F]'), '_');
    stem = stem.replaceAll(RegExp(r'\s+'), '_');
    if (stem.isEmpty) {
      stem = 'openbook_export_${DateTime.now().millisecondsSinceEpoch}';
    }
    return stem.length > 64 ? stem.substring(0, 64) : stem;
  }
}

enum _MdBlockType { h1, h2, h3, quote, listItem, paragraph }

class _MdBlock {
  const _MdBlock(this.type, this.text);

  final _MdBlockType type;
  final String text;
}

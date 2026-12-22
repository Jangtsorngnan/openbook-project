import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:archive/archive.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:openbook_mobile/services/document_service.dart';
import 'package:path/path.dart' as p;
import 'package:pdfrx/pdfrx.dart' as pdf_reader;

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  // Flutter test has no path_provider platform plugin; give PDFium a real
  // local cache path while testing the actual native extraction.
  pdf_reader.Pdfrx.cacheDirectoryPath = Directory.systemTemp.path;
  late Directory tempDir;
  late DocumentService service;

  setUp(() async {
    tempDir = await Directory.systemTemp.createTemp('openbook_doc_test_');
    service = DocumentService(exportDirOverride: tempDir);
  });

  tearDown(() async {
    if (tempDir.existsSync()) {
      await tempDir.delete(recursive: true);
    }
  });

  test('rejects a compressed DOCX with oversized expanded document XML', () {
    final xml = Uint8List(9 * 1024 * 1024);
    final archive = Archive()
      ..addFile(ArchiveFile('word/document.xml', xml.length, xml));
    final bytes = Uint8List.fromList(ZipEncoder().encode(archive));
    expect(bytes.length, lessThan(DocumentService.kMaxAttachmentBytes));
    expect(
      () => service.extractDocxText(bytes),
      throwsA(isA<DocumentServiceException>()),
    );
  });

  test('generates real .md and .docx files and round-trips Chinese text from .docx', () async {
    const sampleMarkdown = '''
# 山谷来信读书笔记

## 核心意象
窗外的小雨与山谷积雪构成了静谧的空间转换 [山谷来信 · C001-B0003]。

> 楼下有人弹琴，四个音符一遍又一遍飘进房间。

- 旅店与末班车
- 钢琴的四音符主题
''';

    final mdExport = await service.createExportedFile(
      filename: '山谷笔记',
      format: 'md',
      title: '山谷来信读书笔记',
      markdownContent: sampleMarkdown,
    );
    expect(mdExport.format, 'md');
    expect(File(mdExport.filePath).existsSync(), isTrue);
    final mdExtracted = await service.extractDocumentFromFile(
      File(mdExport.filePath),
    );
    expect(mdExtracted.extractedText, contains('山谷来信读书笔记'));
    expect(mdExtracted.extractedText, contains('钢琴的四音符主题'));

    final docxExport = await service.createExportedFile(
      filename: '山谷报告',
      format: 'docx',
      title: '山谷来信读书笔记',
      markdownContent: sampleMarkdown,
    );
    expect(docxExport.format, 'docx');
    expect(docxExport.sizeBytes, greaterThan(500));
    expect(File(docxExport.filePath).existsSync(), isTrue);

    final docxExtracted = await service.extractDocumentFromFile(
      File(docxExport.filePath),
    );
    expect(docxExtracted.extractedText, contains('山谷来信读书笔记'));
    expect(docxExtracted.extractedText, contains('核心意象'));
    expect(docxExtracted.extractedText, contains('窗外的小雨与山谷积雪'));
    expect(docxExtracted.extractedText, contains('旅店与末班车'));
  });

  test('generates valid non-empty .pdf with %PDF- header and extracts text cleanly', () async {
    final pdfExport = await service.createExportedFile(
      filename: 'openbook_study',
      format: 'pdf',
      title: 'OpenBook Study Report 山谷来信',
      markdownContent: '''
## Summary 摘要

A Letter from the Valley explores quiet nocturnal arrival and snow-covered silence.
我们到旅店时天早已黑了，窗外下起了小雨。

- Theme: Solitude and memory
''',
    );

    final pdfFile = File(pdfExport.filePath);
    expect(pdfFile.existsSync(), isTrue);
    final bytes = await pdfFile.readAsBytes();
    expect(bytes.length, greaterThan(800));
    expect(utf8.decode(bytes.sublist(0, 5), allowMalformed: true), '%PDF-');

    final extracted = await service.extractDocumentFromFile(pdfFile);
    final normalized = extracted.extractedText.replaceAll(RegExp(r'\s+'), ' ');
    expect(normalized, contains('Letter from the Valley'));
    expect(normalized, contains('Solitude and memory'));

    // Assert CJK round-trip whenever the host OS supplies a system CJK font.
    if (await service.hasSystemCjkFont()) {
      expect(normalized, contains('山谷来信'));
      expect(normalized, contains('我们到旅店时天早已黑了'));
    }
  });

  test(
    'enforces 15 MiB attachment size limit and extracts .txt files',
    () async {
      final txtFile = File(p.join(tempDir.path, 'notes.txt'));
      await txtFile.writeAsString('辩证法与现代性研究摘录\nDialectics notes');
      final att = await service.extractDocumentFromFile(txtFile);
      expect(att.extension, 'txt');
      expect(att.extractedText, contains('辩证法与现代性研究摘录'));

      final oversized = Uint8List(DocumentService.kMaxAttachmentBytes + 1);
      expect(
        () => service.extractDocumentFromBytes(
          fileName: 'huge.txt',
          bytes: oversized,
        ),
        throwsA(isA<DocumentServiceException>()),
      );
    },
  );
}

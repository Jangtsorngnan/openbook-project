import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:openbook_mobile/data/local_storage.dart';
import 'package:openbook_mobile/models/reader_models.dart';
import 'package:openbook_mobile/services/catalog_service.dart';
import 'package:path/path.dart' as p;

void main() {
  test(
    'managed copy metadata, favorites and progress have independent storage',
    () async {
      final root = await Directory.systemTemp.createTemp('openbook-personal-');
      addTearDown(() => root.delete(recursive: true));
      final storage = LocalStorage(rootDir: root);
      const catalog = 'https://fixture.example/A/catalog.json';
      const bookId = 'shared';
      final id = CatalogService.localId(Uri.parse(catalog), bookId);
      final directory = Directory(
        p.join(CatalogService.copies(storage.booksDir).path, id),
      );
      final metadata = File(p.join(directory.path, '数据', '项目.json'));
      final original = File(p.join(directory.path, '数据', '原文', 'C001.json'));
      final receipt = File(p.join(directory.path, '.openbook-receipt.json'));

      Future<void> repopulate() async {
        await original.parent.create(recursive: true);
        await original.writeAsString(
          '[{"id":"C001-B0001","kind":"paragraph","text":"Original"}]',
        );
        await metadata.writeAsString(
          '{"title":"样书","author":"公版作者","source_language":"en"}',
        );
        await receipt.writeAsString(
          jsonEncode({
            'catalog': catalog,
            'id': bookId,
            'sourceName': '来源 A',
            'files': {},
          }),
        );
      }

      await repopulate();
      final book = (await storage.listBooks()).single;
      expect(book.catalogSource, '来源 A');
      await storage.updateBookMetadata(
        bookDirPath: book.dirPath,
        downloadedBook: book,
        author: '本机作者标记',
        isbn: '',
        tags: ['私人标签'],
      );
      expect(await metadata.readAsString(), contains('公版作者'));
      expect((await storage.listBooks()).single.tags, ['私人标签']);
      await storage.saveFavorites({id: book.title});
      await storage.saveProgress(
        ReadingProgress(
          bookId: id,
          chapterId: 'C001',
          blockId: 'C001-B0001',
          updatedAt: DateTime.utc(2026),
        ),
      );

      await directory.delete(recursive: true);
      expect(await storage.listBooks(), isEmpty);
      expect(storage.loadFavorites(), {id: '样书'});
      expect((await storage.loadAllProgress())[id]?.blockId, 'C001-B0001');

      await repopulate();
      final restored = (await storage.listBooks()).single;
      expect(restored.id, id);
      expect(restored.author, '本机作者标记');
      expect(restored.tags, ['私人标签']);
    },
  );
}

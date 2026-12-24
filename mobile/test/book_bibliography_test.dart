import 'package:flutter_test/flutter_test.dart';
import '../lib/models/book_bibliography.dart';
import '../lib/models/book_models.dart';

void main() {
  test('personal download metadata updates preserve work and edition information', () {
    const book = BookSummary(
      id: 'source/book', dirPath: '/test/book', title: 'Book', author: '',
      isbn: '', defaultEdition: 'V1', editions: ['V1'], startChapter: 'C001',
      chapterIds: ['C001'], tags: [], catalogSource: 'Synthetic source',
      bibliography: {'description': 'Work', 'edition_metadata': {'V1': {'description': 'Edition'}}},
    );
    final updated = book.copyWith(author: 'Personal author', tags: ['个人标签']);
    expect(updated.bibliography, book.bibliography);
    expect(updated.tags, ['个人标签']);
    expect(bookBibliography(updated.bibliography, 'V1').last.lines, ['Edition']);
  });

  test('bibliographic details show only selected edition and validated ISBNs', () {
    final meta = <String, dynamic>{
      'description': 'Work',
      'isbn': '0306406152',
      'source_edition': {'isbn': '978-0-306-40615-7', 'source_url': 'http://192.168.1.1/book'},
      'edition_metadata': {'V1': {'description': 'Chinese', 'isbn': 'not an ISBN'}, 'JA': {'description': 'Japanese'}},
      'reference_editions': [{'title': 'Reference', 'isbn': '0306406152','language':'德语'},{'description':List.filled(2001,'x').join(),'source_url':'https://example.org:8443/private'},{'source_url':'https://@example.org/private'},{'source_url':'https://test.onion/private'},{'source_url':'https://example.org/?private'}],
    };
    final v1 = bookBibliography(meta, 'V1');
    final current = v1.singleWhere((s) => s.title == '当前译本');
    expect(current.lines, ['Chinese']);
    expect(v1.singleWhere((s) => s.title == '原文底本').lines, ['ISBN：9780306406157']);
    expect(v1.singleWhere((s) => s.title == '参考版本').lines, ['书名：Reference','ISBN：0306406152','语言：de']);
    expect(bookBibliography(meta, 'JA').singleWhere((s) => s.title == '当前译本').lines, ['Japanese']);
    expect(bookBibliography({}, 'V1'), isEmpty);
  });
}

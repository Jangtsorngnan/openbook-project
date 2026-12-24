import 'package:flutter_test/flutter_test.dart';
import '../lib/models/book_bibliography.dart';

void main() {
  test('bibliographic details show only selected edition and validated ISBNs', () {
    final meta = <String, dynamic>{
      'description': 'Work',
      'isbn': '0306406152',
      'source_edition': {'isbn': '978-0-306-40615-7', 'source_url': 'http://192.168.1.1/book'},
      'edition_metadata': {'V1': {'description': 'Chinese', 'isbn': 'not an ISBN'}, 'JA': {'description': 'Japanese'}},
      'reference_editions': [{'title': 'Reference', 'isbn': '0306406152'}],
    };
    final v1 = bookBibliography(meta, 'V1');
    final current = v1.singleWhere((s) => s.title == '当前译本');
    expect(current.lines, ['Chinese']);
    expect(v1.singleWhere((s) => s.title == '原文底本').lines, ['ISBN：9780306406157']);
    expect(v1.singleWhere((s) => s.title == '参考版本').lines, ['书名：Reference','ISBN：0306406152']);
    expect(bookBibliography(meta, 'JA').singleWhere((s) => s.title == '当前译本').lines, ['Japanese']);
    expect(bookBibliography({}, 'V1'), isEmpty);
  });
}

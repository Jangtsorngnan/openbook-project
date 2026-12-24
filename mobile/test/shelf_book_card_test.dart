import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:openbook_mobile/models/book_models.dart';
import 'package:openbook_mobile/widgets/shelf_book_card.dart';

void main() {
  test('shelf language ordering prioritizes explicit filter, UI fallback, and readable default', () {
    final book = BookSummary(
      id: 'languages', dirPath: '', title: '多语言书',
      author: '', isbn: '', defaultEdition: 'JA',
      editions: const ['DE', 'ES', 'FR', 'JA', 'RU', 'ZH', 'DE2', 'EMPTY'],
      startChapter: 'C001', chapterIds: const ['C001'], tags: const [],
      sourceLanguage: 'en',
      editionLanguages: const {
        'DE': 'de', 'ES': 'es', 'FR': 'fr', 'JA': 'ja', 'RU': 'ru',
        'ZH': 'zh', 'DE2': 'de', 'EMPTY': 'it',
      },
      readableEditions: const ['DE', 'ES', 'FR', 'JA', 'RU', 'ZH', 'DE2'],
    );
    expect(book.languageSummary(maxTranslations: 2), '原 英 · 译 中 日');
    expect(book.languageSummary(), '原 英 · 译 中 日 德 西 法 俄');
    expect(book.languageSummary(maxTranslations: 2, preferredLanguage: 'fr'),
        '原 英 · 译 法 日');
    expect(book.languageSummary(preferredLanguage: 'en'), book.languageSummary());
    expect(book.languageSummary(preferredLanguage: 'fr-CA'),
        '原 英 · 译 法 日 德 西 俄 中');
    expect(book.copyWith(defaultEdition: 'EMPTY').languageSummary(maxTranslations: 2),
        '原 英 · 译 中 德');
  });

  testWidgets('six-language card shows ordered fold and dialog', (tester) async {
    const book = BookSummary(
      id: 'language-card', dirPath: '', title: '多语言书', author: '作者',
      isbn: '', defaultEdition: 'JA',
      editions: ['DE', 'ES', 'FR', 'JA', 'RU', 'ZH'],
      startChapter: 'C001', chapterIds: ['C001'], tags: [],
      sourceLanguage: 'en',
      editionLanguages: {
        'DE': 'de', 'ES': 'es', 'FR': 'fr', 'JA': 'ja', 'RU': 'ru', 'ZH': 'zh',
      },
    );
    await tester.pumpWidget(MaterialApp(home: Scaffold(body: Center(
      child: SizedBox(width: 380, height: 140, child: ShelfBookCard(
        book: book, einkMode: false, listMode: true,
        preferredLanguage: 'fr', onOpen: () {},
        cover: const ColoredBox(color: Colors.grey),
      )),
    ))));
    final language = find.byKey(const Key('book_languages_language-card'));
    expect(tester.widget<Text>(language).data, '原 英 · 译 法 日');
    final more = find.byKey(const Key('book_more_languages_language-card'));
    expect(find.descendant(of: more, matching: find.text('+4')), findsOneWidget);
    await tester.tap(more);
    await tester.pumpAndSettle();
    expect(find.text('原 英 · 译 法 日 德 西 俄 中'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  // Both public and private shelves render this shared card. The public
  // variant also carries a source and acquisition action.
  for (final isPublic in [false, true]) {
    for (final listMode in [false, true]) {
      testWidgets(
        'long bookshelf title ellipsizes (public=$isPublic, list=$listMode)',
        (tester) async {
          const title = '德意志意识形态（费尔巴哈篇·1926刊本）'
              '超长标题与原书副标题必须完整保留';
          final book = BookSummary(
            id: 'long-title',
            dirPath: '',
            title: title,
            author: '作者',
            isbn: '',
            defaultEdition: 'V1',
            editions: const ['V1'],
            startChapter: 'C001',
            chapterIds: const ['C001'],
            tags: const [],
            catalogSource: isPublic ? '官方书库' : null,
          );
          var opened = false;
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: Center(
                  child: SizedBox(
                    width: listMode ? 320 : 145,
                    height: listMode ? 130 : 250,
                    child: ShelfBookCard(
                      book: book,
                      einkMode: false,
                      listMode: listMode,
                      cover: const ColoredBox(color: Colors.grey),
                      actionLabel: isPublic ? '获取' : null,
                      onAction: isPublic ? () {} : null,
                      onOpen: () => opened = true,
                    ),
                  ),
                ),
              ),
            ),
          );
          final card = find.byKey(const Key('book_card_long-title'));
          final titleFinder = find.descendant(
            of: card,
            matching: find.text(title),
          );
          expect(titleFinder, findsOneWidget);
          final text = tester.widget<Text>(titleFinder);
          expect(text.data, title, reason: 'Do not truncate the underlying text');
          expect(text.maxLines, 1);
          expect(text.overflow, TextOverflow.ellipsis);
          final paragraph = tester.renderObject<RenderParagraph>(titleFinder);
          expect(paragraph.didExceedMaxLines, isTrue);
          expect(tester.takeException(), isNull);
          await tester.tap(titleFinder);
          expect(opened, isTrue);
          expect(book.title, title);
        },
      );
    }
  }
}

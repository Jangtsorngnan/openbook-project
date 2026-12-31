import 'package:flutter_test/flutter_test.dart';
import 'package:openbook_mobile/services/local_web_server.dart';

void main() {
  test('only exact bundled localhost origin may navigate', () {
    expect(isLocalWebUri(Uri.parse('$localWebOrigin/#reader')), isTrue);
    for (final url in [
      'http://localhost:18787/',
      'http://127.0.0.1:18788/',
      'https://127.0.0.1:18787/',
      'http://127.0.0.1:18787.evil.example/',
      'http://user@127.0.0.1:18787/',
      'https://evil.example/',
      'file:///data/local/foo',
      'javascript:alert(1)',
      'data:text/html,foo',
    ]) {
      expect(isLocalWebUri(Uri.tryParse(url)), isFalse, reason: url);
    }
  });

  test('bootstrap accepts only the authenticated native ABI response shape', () {
    final ticket = List.filled(64, 'a').join();
    final session = LocalWebSession.parse(
      '{"ok":true,"origin":"$localWebOrigin","bootstrap":"$ticket"}',
    );
    expect(session.bootstrapUri.toString(),
        '$localWebOrigin$localBootstrapRoute');
    expect(session.bootstrapUri.hasQuery, isFalse);
    for (final json in [
      '{"ok":false,"origin":"$localWebOrigin","bootstrap":"$ticket"}',
      '{"ok":true,"origin":"http://evil.example","bootstrap":"$ticket"}',
      '{"ok":true,"origin":"$localWebOrigin","bootstrap":"bad"}',
    ]) {
      expect(() => LocalWebSession.parse(json), throwsFormatException);
    }
  });
}

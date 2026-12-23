import 'package:http/http.dart' as http;

/// Do not forward user keys or selected text to redirected URLs.
Future<http.Response> sendNoRedirect(
  http.Client client,
  String method,
  Uri uri, {
  required Map<String, String> headers,
  String? body,
}) async {
  if (uri.scheme != 'https' || uri.host.isEmpty || uri.userInfo.isNotEmpty) {
    throw const FormatException('API endpoint must use HTTPS');
  }
  final request = http.Request(method, uri)
    ..followRedirects = false
    ..headers.addAll(headers);
  if (body != null) request.body = body;
  return http.Response.fromStream(await client.send(request));
}

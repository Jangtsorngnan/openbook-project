import Flutter
import UIKit
import XCTest
@testable import Runner

class RunnerTests: XCTestCase {
  private func request(_ url: String, method: String = "GET") -> URLRequest {
    var request = URLRequest(url: URL(string: url)!)
    request.httpMethod = method
    return request
  }

  func testNativeIPCRoutes() throws {
    let home = try IPCRoute.request(request("openbook-app://reader/"))
    XCTAssertEqual(home["path"] as? [String], [])
    let style = try IPCRoute.request(request("openbook-app://reader/web/style.css?v=30"))
    XCTAssertEqual(style["path"] as? [String], ["web", "style.css"])
    XCTAssertNil(style["edition"])
    XCTAssertTrue(IPCRoute.allowedNavigation(URL(string: "openbook-app://reader/#reader")))
    XCTAssertFalse(IPCRoute.allowedNavigation(URL(string: "openbook-app://reader/api/books")))
    XCTAssertFalse(IPCRoute.allowedNavigation(URL(string: "openbook-app://reader/?v=1")))
    let chapter = try IPCRoute.request(request(
      "openbook-app://reader/api/book/local_test/chapter/C001?edition=JA", method: "HEAD"
    ))
    XCTAssertEqual(chapter["method"] as? String, "HEAD")
    XCTAssertEqual(chapter["path"] as? [String], ["api", "book", "local_test", "chapter", "C001"])
    XCTAssertEqual(chapter["edition"] as? String, "JA")
  }

  func testRejectExternalMalformedAndWriteRequests() {
    for url in [
      "https://reader/api/books",
      "openbook-app://evil/api/books",
      "openbook-app://user@reader/api/books",
      "openbook-app://reader:1/api/books",
      "openbook-app://reader/api//books",
      "openbook-app://reader/web/offline-worker.js",
      "openbook-app://reader/web/style.css?v=https://evil.example",
      "openbook-app://reader/api/book/local_test/cover?edition=JA",
      "openbook-app://reader/api/book/a%2Fb",
      "openbook-app://reader/api/book/a%252Fb",
      "openbook-app://reader/api/book/%2e%2e",
      "openbook-app://reader/api/books?url=https://example.com",
      "openbook-app://reader/api/book/local_test?edition=A&edition=B"
    ] {
      XCTAssertThrowsError(try IPCRoute.request(request(url)), url)
    }
    XCTAssertThrowsError(try IPCRoute.request(
      request("openbook-app://reader/api/books", method: "POST")
    ))
    var withBody = request("openbook-app://reader/api/books")
    withBody.httpBody = Data([0x41])
    XCTAssertThrowsError(try IPCRoute.request(withBody))
  }
  func testScriptBridgeCatalogBoundary() throws {
    let books = try IPCRoute.scriptRequest(["method":"GET", "path":"/api/books"])
    XCTAssertEqual(books["path"] as? [String], ["api", "books"])
    let source = String(repeating: "a", count: 64)
    let catalog = try IPCRoute.scriptRequest(["method":"GET", "path":"/api/libraries/\(source)/catalog?q=Kant&page=1"], catalog: true)
    XCTAssertEqual(catalog["query"] as? [String:String], ["q":"Kant", "page":"1"])
    XCTAssertThrowsError(try IPCRoute.scriptRequest(["method":"GET", "path":"/api/libraries"]))
    XCTAssertThrowsError(try IPCRoute.scriptRequest(["method":"GET", "path":"/api/libraries/\(source)/catalog?url=https://example.com"], catalog: true))
    XCTAssertThrowsError(try IPCRoute.scriptRequest(["method":"POST", "path":"/api/ai/chat", "body":"{}"], catalog: true))
    XCTAssertThrowsError(try IPCRoute.scriptRequest(["method":"POST", "path":"/api/libraries", "body":"{}"], catalog: true))
    XCTAssertThrowsError(try IPCRoute.scriptRequest(["method":"GET", "path":"/api/books", "body":"{}"], catalog: true))
    let mutation = try IPCRoute.scriptRequest(["method":"POST", "path":"/api/libraries", "body":"{\"name\":\"Test\",\"url\":\"https://example.com\"}"], catalog: true)
    XCTAssertNotNil(mutation["body_b64"])
  }
}

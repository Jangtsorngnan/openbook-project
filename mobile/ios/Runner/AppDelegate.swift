import Flutter
import UIKit
import WebKit
import Foundation
import Darwin

@main
@objc class AppDelegate: FlutterAppDelegate, FlutterImplicitEngineDelegate {
  override func application(
    _ application: UIApplication,
    didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
  ) -> Bool {
    return super.application(application, didFinishLaunchingWithOptions: launchOptions)
  }

  func didInitializeImplicitFlutterEngine(_ engineBridge: FlutterImplicitEngineBridge) {
    GeneratedPluginRegistrant.register(with: engineBridge.pluginRegistry)
    if let registrar = engineBridge.pluginRegistry.registrar(forPlugin: "OpenBookIpcWebView") {
      registrar.register(OpenBookIPCViewFactory(), withId: "dev.openbook/ipc_webview")
    }
  }
}

// Experimental no-TCP bridge. No arbitrary JS/HTTP forwarding, file paths
// from JS, global ATS exceptions or private WebKit APIs.
private enum IPCFailure: Error {
  case unavailable, invalidRoot, invalidRequest, invalidResponse, notStarted
}

private final class RustIPC {
  typealias Start = @convention(c) (UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?
  typealias Request = @convention(c) (UnsafePointer<UInt8>, Int) -> UnsafeMutablePointer<CChar>?
  typealias State = @convention(c) () -> Bool
  typealias Free = @convention(c) (UnsafeMutablePointer<CChar>) -> Void

  private let handle: UnsafeMutableRawPointer
  private let startFn: Start
  private let requestFn: Request
  private let healthFn: State
  private let stopFn: State
  private let freeFn: Free

  init() throws {
    guard let h = dlopen(nil, RTLD_NOW) else { throw IPCFailure.unavailable }
    guard let start = dlsym(h, "ob_ipc_start"),
          let request = dlsym(h, "ob_ipc_request"),
          let health = dlsym(h, "ob_ipc_health"),
          let stop = dlsym(h, "ob_ipc_stop"),
          let free = dlsym(h, "ob_ipc_string_free") else {
      dlclose(h)
      throw IPCFailure.unavailable
    }
    handle = h
    startFn = unsafeBitCast(start, to: Start.self)
    requestFn = unsafeBitCast(request, to: Request.self)
    healthFn = unsafeBitCast(health, to: State.self)
    stopFn = unsafeBitCast(stop, to: State.self)
    freeFn = unsafeBitCast(free, to: Free.self)
  }

  deinit { dlclose(handle) }

  private func decode(_ pointer: UnsafeMutablePointer<CChar>?) throws -> [String: Any] {
    guard let pointer else { throw IPCFailure.invalidResponse }
    defer { freeFn(pointer) }
    let bytes = Data(String(cString: pointer).utf8)
    guard let decoded = try JSONSerialization.jsonObject(with: bytes) as? [String: Any],
          decoded["ok"] as? Bool == true else {
      throw IPCFailure.invalidResponse
    }
    return decoded
  }

  func start(root: URL) throws {
    let response = try root.path.withCString { try decode(startFn($0)) }
    guard let contract = response["result"] as? [String: Any],
          contract["transport"] as? String == "native-ipc",
          contract["protocol"] as? Int == 1 else {
      stop()
      throw IPCFailure.invalidResponse
    }
    guard healthFn() else { stop(); throw IPCFailure.notStarted }
  }

  func request(_ json: [String: Any]) throws -> [String: Any] {
    guard healthFn() else { throw IPCFailure.notStarted }
    let bytes = try JSONSerialization.data(withJSONObject: json)
    let decoded = try bytes.withUnsafeBytes { raw in
      guard let ptr = raw.bindMemory(to: UInt8.self).baseAddress else {
        throw IPCFailure.invalidRequest
      }
      return try decode(requestFn(ptr, raw.count))
    }
    guard let result = decoded["result"] as? [String: Any] else {
      throw IPCFailure.invalidResponse
    }
    return result
  }

  func stop() { _ = stopFn() }
}

// Internal request/response routing: only the canonical bundled scheme and
// typed Rust IPC paths are accepted. Static ?v= cache hints are discarded.
enum IPCRoute {
  static let home = URL(string: "openbook-app://reader/")!

  static func allowedOrigin(_ url: URL?) -> Bool {
    guard let url else { return false }
    return url.absoluteString.utf8.count <= 8192 &&
      url.scheme == "openbook-app" && url.host == "reader" &&
      url.port == nil && url.user == nil && url.password == nil
  }

  static func allowedNavigation(_ url: URL?) -> Bool {
    guard let url, allowedOrigin(url),
          let components = URLComponents(url: url, resolvingAgainstBaseURL: false) else {
      return false
    }
    return components.percentEncodedPath == "/" &&
      components.percentEncodedQuery == nil
  }

  static func request(_ request: URLRequest) throws -> [String: Any] {
    guard let url = request.url, allowedOrigin(url),
          let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
          let method = request.httpMethod, ["GET", "HEAD"].contains(method),
          request.httpBody == nil, request.httpBodyStream == nil else {
      throw IPCFailure.invalidRequest
    }
    let raw = parts.percentEncodedPath
    let segments: [String]
    if raw.isEmpty || raw == "/" {
      segments = []
    } else {
      guard raw.hasPrefix("/") else { throw IPCFailure.invalidRequest }
      segments = try raw.dropFirst().split(separator: "/", omittingEmptySubsequences: false)
        .map { segment in
          guard let decoded = String(segment).removingPercentEncoding,
                !decoded.isEmpty, decoded != ".", decoded != "..",
                decoded.utf8.count <= 256,
                !decoded.contains("/"), !decoded.contains("\\"),
                !decoded.contains("%"), !decoded.contains(":"), !decoded.contains("\0") else {
            throw IPCFailure.invalidRequest
          }
          return decoded
        }
    }
    let staticRoute = segments.first == "web" && segments.count == 2 &&
      segments.last != "offline-worker.js"
    let bookRoute = segments.count >= 3 && segments[0] == "api" && segments[1] == "book" &&
      (segments.count == 3 || (segments.count == 4 && segments[3] == "cover") ||
       (segments.count == 5 && ["chapter", "image"].contains(segments[3])))
    guard segments.isEmpty || staticRoute || segments == ["api", "books"] || bookRoute else {
      throw IPCFailure.invalidRequest
    }
    let allowsEdition = bookRoute &&
      (segments.count == 3 || (segments.count == 5 && segments[3] == "chapter"))
    var result: [String: Any] = ["method": method, "path": segments]
    var seen = Set<String>()
    for query in parts.queryItems ?? [] {
      guard seen.insert(query.name).inserted else { throw IPCFailure.invalidRequest }
      if staticRoute && query.name == "v", let value = query.value,
         !value.isEmpty, value.utf8.count <= 64,
         value.range(of: "^[A-Za-z0-9._-]+$", options: .regularExpression) != nil {
        continue
      }
      if allowsEdition, query.name == "edition",
         let value = query.value, !value.isEmpty, value.utf8.count <= 180 {
        result["edition"] = value
      } else { throw IPCFailure.invalidRequest }
    }
    return result
  }
}

private final class IPCSchemeHandler: NSObject, WKURLSchemeHandler {
  private let queue = DispatchQueue(label: "dev.openbook.ipc.rust")
  private var rust: RustIPC? // Accessed on queue only.
  private var tasks = Set<ObjectIdentifier>() // Accessed on main only.
  private var closed = false // Accessed on main only.

  func start(root: URL, completion: @escaping (Bool) -> Void) {
    queue.async {
      do {
        let service = try RustIPC()
        try service.start(root: root)
        self.rust = service
        DispatchQueue.main.async { completion(!self.closed) }
      } catch {
        DispatchQueue.main.async { completion(false) }
      }
    }
  }

  func close() {
    guard !closed else { return }
    closed = true
    tasks.removeAll()
    queue.async {
      self.rust?.stop()
      self.rust = nil
    }
  }

  func webView(_ webView: WKWebView, start urlSchemeTask: WKURLSchemeTask) {
    guard !closed else {
      urlSchemeTask.didFailWithError(IPCFailure.notStarted)
      return
    }
    let id = ObjectIdentifier(urlSchemeTask)
    tasks.insert(id)
    let request = urlSchemeTask.request
    queue.async {
      do {
        let payload = try IPCRoute.request(request)
        guard let rust = self.rust else { throw IPCFailure.notStarted }
        let result = try rust.request(payload)
        guard let status = result["status"] as? Int, (200...599).contains(status),
              let headers = result["headers"] as? [String: String],
              let encoded = result["body_b64"] as? String,
              let body = Data(base64Encoded: encoded),
              let url = request.url else { throw IPCFailure.invalidResponse }
        // Redirects are not part of this IPC contract. No cookies or external
        // CORS widening accepted; enforce an outbound-blocking CSP independently.
        guard !(300...399).contains(status) else { throw IPCFailure.invalidResponse }
        var allowed = [String: String]()
        for (key, value) in headers where
          ["content-type", "cache-control", "x-content-type-options", "content-disposition", "x-chapter-revision"]
            .contains(key.lowercased()) {
          allowed[key] = value
        }
        guard let csp = headers.first(where: { $0.key.lowercased() == "content-security-policy" })?.value,
              !csp.isEmpty else { throw IPCFailure.invalidResponse }
        if (payload["path"] as? [String]) == [] {
          // Only the bundled HTML document needs custom-scheme origin
          // adaptation. Keep every Rust directive; add a more restrictive
          // policy, without relaxing any book-generated media CSP.
          allowed["Content-Security-Policy"] =
            csp.replacingOccurrences(of: "'self'", with: "openbook-app://reader") +
            ", default-src openbook-app://reader; script-src openbook-app://reader; style-src openbook-app://reader; img-src openbook-app://reader data: blob:; font-src openbook-app://reader data:; connect-src openbook-app://reader; frame-src 'none'; worker-src 'none'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'none'"
        } else {
          allowed["Content-Security-Policy"] = csp
        }
        allowed["Referrer-Policy"] = "no-referrer"
        guard let response = HTTPURLResponse(url: url, statusCode: status,
            httpVersion: "HTTP/1.1", headerFields: allowed) else {
          throw IPCFailure.invalidResponse
        }
        DispatchQueue.main.async {
          guard self.tasks.contains(id), !self.closed else { return }
          urlSchemeTask.didReceive(response)
          guard self.tasks.contains(id), !self.closed else { return }
          if request.httpMethod != "HEAD" { urlSchemeTask.didReceive(body) }
          guard self.tasks.remove(id) != nil, !self.closed else { return }
          urlSchemeTask.didFinish()
        }
      } catch {
        DispatchQueue.main.async {
          guard self.tasks.remove(id) != nil, !self.closed else { return }
          urlSchemeTask.didFailWithError(IPCFailure.invalidRequest)
        }
      }
    }
  }

  func webView(_ webView: WKWebView, stop urlSchemeTask: WKURLSchemeTask) {
    tasks.remove(ObjectIdentifier(urlSchemeTask))
  }
}

private final class OpenBookIPCViewFactory: NSObject, FlutterPlatformViewFactory {
  func createArgsCodec() -> FlutterMessageCodec & NSObjectProtocol {
    FlutterStandardMessageCodec.sharedInstance()
  }

  func create(withFrame frame: CGRect, viewIdentifier viewId: Int64,
              arguments args: Any?) -> FlutterPlatformView {
    OpenBookIPCView(frame: frame, arguments: args)
  }
}

private final class OpenBookIPCView: NSObject, FlutterPlatformView, WKNavigationDelegate {
  private let container: UIView
  private let status = UILabel()
  private let handler = IPCSchemeHandler()
  private var webView: WKWebView?

  init(frame: CGRect, arguments: Any?) {
    container = UIView(frame: frame)
    super.init()
    status.text = "本机网页实验启动中…"
    status.textAlignment = .center
    status.numberOfLines = 0
    status.frame = container.bounds
    status.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    container.addSubview(status)

    guard let root = Self.validateRoot(arguments) else {
      fail()
      return
    }
    handler.start(root: root) { [weak self] ok in
      guard let self else { return }
      guard ok else { self.fail(); return }
      self.configure()
    }
  }

  private static func validateRoot(_ args: Any?) -> URL? {
    guard let values = args as? [String: Any], let raw = values["root"] as? String,
          let support = FileManager.default.urls(for: .applicationSupportDirectory,
            in: .userDomainMask).first else { return nil }
    let expected = support.appendingPathComponent("openbook-ipc-poc", isDirectory: true)
      .standardizedFileURL
    let requested = URL(fileURLWithPath: raw, isDirectory: true).standardizedFileURL
    guard requested.path == expected.path,
          requested.resolvingSymlinksInPath().path == expected.resolvingSymlinksInPath().path,
          (try? requested.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey]).isDirectory) == true,
          (try? requested.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink) == false else {
      return nil
    }
    return requested
  }

  private func configure() {
    let config = WKWebViewConfiguration()
    config.setURLSchemeHandler(handler, forURLScheme: "openbook-app")
    config.websiteDataStore = .default()
    // Prevent outgoing ordinary network requests independently of CSP.
    let rules = """
      [{"trigger":{"url-filter":"^(https?|wss?|file)://"},"action":{"type":"block"}}]
      """
    WKContentRuleListStore.default().compileContentRuleList(
      forIdentifier: "OpenBookIPCBlockExternal", encodedContentRuleList: rules
    ) { [weak self] list, _ in
      DispatchQueue.main.async {
        guard let self, let list else { self?.fail(); return }
        config.userContentController.add(list)
        let webView = WKWebView(frame: self.container.bounds, configuration: config)
        webView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        webView.navigationDelegate = self
        self.webView = webView
        self.status.removeFromSuperview()
        self.container.addSubview(webView)
        webView.load(URLRequest(url: IPCRoute.home))
      }
    }
  }

  private func fail() {
    handler.close()
    webView?.stopLoading()
    webView?.removeFromSuperview()
    webView = nil
    status.text = "本机 IPC 实验不可用，请使用普通 Flutter 版。"
    if status.superview == nil { container.addSubview(status) }
  }

  func view() -> UIView { container }

  func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction,
               decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
    let allowed = navigationAction.targetFrame?.isMainFrame == true &&
      IPCRoute.allowedNavigation(navigationAction.request.url)
    decisionHandler(allowed ? .allow : .cancel)
  }

  func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!,
               withError error: Error) { fail() }

  deinit { handler.close() }
}

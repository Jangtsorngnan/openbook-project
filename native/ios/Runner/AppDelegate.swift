import UIKit
import WebKit
import Foundation
import Darwin

@main
final class AppDelegate: UIResponder, UIApplicationDelegate {
  var window: UIWindow?
  private var reader: OpenBookIPCView?

  func application(_ application: UIApplication,
                   didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]?) -> Bool {
    let window = UIWindow(frame: UIScreen.main.bounds)
    let controller = UIViewController()
    controller.view.backgroundColor = .systemBackground
    let reader = OpenBookIPCView(frame: controller.view.bounds)
    self.reader = reader
    let view = reader.view()
    controller.view.addSubview(view)
    view.translatesAutoresizingMaskIntoConstraints = false
    let safe = controller.view.safeAreaLayoutGuide
    NSLayoutConstraint.activate([
      view.leadingAnchor.constraint(equalTo: safe.leadingAnchor),
      view.trailingAnchor.constraint(equalTo: safe.trailingAnchor),
      view.topAnchor.constraint(equalTo: safe.topAnchor),
      view.bottomAnchor.constraint(equalTo: safe.bottomAnchor)
    ])
    self.window = window
    window.rootViewController = controller
    window.makeKeyAndVisible()
    return true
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
  private let catalogStartFn: Start?
  private let mutationFn: Request?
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
    catalogStartFn = dlsym(h, "ob_ipc_start_catalog").map { unsafeBitCast($0, to: Start.self) }
    mutationFn = dlsym(h, "ob_ipc_mutation").map { unsafeBitCast($0, to: Request.self) }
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

  func start(root: URL, catalog: Bool) throws {
    guard let starter = catalog ? catalogStartFn : startFn else { throw IPCFailure.unavailable }
    let response = try root.path.withCString { try decode(starter($0)) }
    guard let contract = response["result"] as? [String: Any],
          contract["transport"] as? String == "native-ipc",
          contract["protocol"] as? Int == 1,
          !catalog || contract["catalog"] as? Bool == true else {
      stop()
      throw IPCFailure.invalidResponse
    }
    guard healthFn() else { stop(); throw IPCFailure.notStarted }
  }

  func request(_ json: [String: Any], mutation: Bool = false) throws -> [String: Any] {
    guard let call = mutation ? mutationFn : requestFn else { throw IPCFailure.unavailable }
    guard healthFn() else { throw IPCFailure.notStarted }
    let bytes = try JSONSerialization.data(withJSONObject: json)
    let decoded = try bytes.withUnsafeBytes { raw in
      guard let ptr = raw.bindMemory(to: UInt8.self).baseAddress else {
        throw IPCFailure.invalidRequest
      }
      return try decode(call(ptr, raw.count))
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

  static func scriptRequest(_ body: [String: Any], catalog: Bool = false) throws -> [String: Any] {
    guard Set(body.keys).isSubset(of: ["method", "path", "body"]),
          let method = body["method"] as? String,
          let path = body["path"] as? String, path.hasPrefix("/api/"),
          path.utf8.count <= 8192, !path.contains("#"), !path.contains("\\"),
          let url = URL(string: home.absoluteString + String(path.dropFirst())),
          let parts = URLComponents(url: url, resolvingAgainstBaseURL: false) else {
      throw IPCFailure.invalidRequest
    }
    var req = URLRequest(url: url)
    req.httpMethod = method
    if body["body"] == nil, let payload = try? request(req),
       let segments = payload["path"] as? [String], segments.first == "api" {
      return payload
    }
    guard catalog, ["GET", "HEAD", "POST", "DELETE"].contains(method) else {
      throw IPCFailure.invalidRequest
    }
    let segments = try parts.percentEncodedPath.dropFirst().split(separator: "/", omittingEmptySubsequences: false).map { part in
      guard let decoded = String(part).removingPercentEncoding,
            !decoded.isEmpty, decoded != ".", decoded != "..", decoded.utf8.count <= 180,
            !decoded.contains("/"), !decoded.contains("\\"), !decoded.contains("%"),
            !decoded.contains(":"), !decoded.contains("\0") else { throw IPCFailure.invalidRequest }
      return decoded
    }
    func source(_ value: String) -> Bool { value.range(of: "^[0-9a-f]{64}$", options: .regularExpression) != nil }
    func book(_ value: String) -> Bool { value.range(of: "^[A-Za-z0-9._-]{1,120}$", options: .regularExpression) != nil }
    let read = ["GET", "HEAD"].contains(method)
    if method == "POST", segments.count == 3, segments[0] == "api", segments[1] == "ai",
       ["chat","test"].contains(segments[2]), parts.percentEncodedQuery == nil,
       let raw = body["body"] as? String, raw.utf8.count <= 65536,
       let json = try JSONSerialization.jsonObject(with: Data(raw.utf8)) as? [String: Any],
       let llm = json["llm"] as? [String: Any], let url = llm["base_url"] as? String,
       url.utf8.count <= 500,
       url.range(of: "^https://[A-Za-z0-9.:-]+(/[A-Za-z0-9._/-]*)?$", options: .regularExpression) != nil {
      return ["method": method, "path": segments, "body_b64": Data(raw.utf8).base64EncodedString()]
    }
    if method == "POST", segments.count == 6, segments[0] == "api", segments[1] == "transfer",
       parts.percentEncodedQuery == nil, ["zip","json","docx"].contains(segments[2]),
       segments[3].utf8.count == 32, segments[3].allSatisfy({ $0.isASCII && $0.isHexDigit }),
       let size = Int(segments[4]), (1...167772160).contains(size) {
      var packet: [String: Any] = ["method": method, "path": segments]
      if segments[5] == "finish", body["body"] == nil { return packet }
      guard let offset = Int(segments[5]), (0..<size).contains(offset),
            let data = body["body"] as? String, (1...65536).contains(data.utf8.count)
        else { throw IPCFailure.invalidRequest }
      packet["body_b64"] = data
      return packet
    }
    let libraries = segments.count >= 2 && segments[0] == "api" && segments[1] == "libraries"
    let catalogRoute = libraries && segments.count == 4 && source(segments[2]) && segments[3] == "catalog"
    let copyBook = libraries && segments.count >= 5 && source(segments[2]) && segments[3] == "books" && book(segments[4])
    let search = segments == ["api", "search"]
    let list = segments == ["api", "libraries"]
    let delete = method == "DELETE" && libraries &&
      (segments == ["api", "libraries", "catalogs"] || catalogRoute ||
        (segments.count == 3 && source(segments[2])) ||
        (segments.count == 4 && segments[2] == "copies" &&
         segments[3].range(of: "^r[0-9a-f]{64}$", options: .regularExpression) != nil))
    let post = method == "POST" && (list || catalogRoute || (copyBook && segments.count == 5))
    guard (read && (list || catalogRoute || (search || segments == ["api", "search", "status"]) || (copyBook && segments.count == 6 && segments[5] == "cover"))) ||
          delete || post else { throw IPCFailure.invalidRequest }
    let queryKeys: Set<String> = read && catalogRoute ? ["q", "field", "language", "page"] :
      read && search ? ["q", "field", "tags", "shelf", "limit", "mode"] : []
    var query = [String: String]()
    var formParts = parts
    // URLSearchParams encodes spaces as +; preserve percent-encoded literal plus.
    formParts.percentEncodedQuery = parts.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%20")
    for item in formParts.queryItems ?? [] {
      guard queryKeys.contains(item.name), query[item.name] == nil,
            let value = item.value, value.utf8.count <= 4096 else { throw IPCFailure.invalidRequest }
      query[item.name] = value
    }
    var payload: [String: Any] = ["method": method, "path": segments]
    if !query.isEmpty { payload["query"] = query }
    if let raw = body["body"] {
      guard post, (list || copyBook), let string = raw as? String, string.utf8.count <= 65536,
            let json = try JSONSerialization.jsonObject(with: Data(string.utf8)) as? [String: String],
            Set(json.keys) == (list ? Set(["name", "url"]) : Set(["revision"])) else {
        throw IPCFailure.invalidRequest
      }
      payload["body_b64"] = try JSONSerialization.data(withJSONObject: json).base64EncodedString()
    } else if method == "POST" && (list || copyBook) { throw IPCFailure.invalidRequest }
    return payload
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

private final class IPCSchemeHandler: NSObject, WKURLSchemeHandler, WKScriptMessageHandlerWithReply, UIDocumentPickerDelegate {
  private var sandbox: URL?
  private var exportCompletion: ((Bool) -> Void)?

  private func export(_ name: String, from controller: UIViewController?,
                      completion: @escaping (Bool) -> Void) {
    guard let sandbox else { completion(false); return }
    let source = sandbox.appendingPathComponent("transfer").appendingPathComponent(name)
    let cleanup = { (ok: Bool) in
      try? FileManager.default.removeItem(at: source)
      completion(ok)
    }
    guard let controller, controller.presentedViewController == nil, exportCompletion == nil
      else { cleanup(false); return }
    let picker = UIDocumentPickerViewController(forExporting: [source], asCopy: true)
    exportCompletion = cleanup
    picker.delegate = self
    controller.present(picker, animated: true)
  }

  func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
    let done = exportCompletion
    exportCompletion = nil
    done?(false)
  }

  func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
    let done = exportCompletion
    exportCompletion = nil
    done?(!urls.isEmpty)
  }

  private let queue = DispatchQueue(label: "dev.openbook.ipc.rust", attributes: .concurrent)
  private var rust: RustIPC? // Accessed on queue only.
  private var tasks = Set<ObjectIdentifier>() // Accessed on main only.
  private var closed = false // Accessed on main only.
  private var catalog = false
  private var mutationPending = false
  private var pendingReads = 0 // Accessed on main only.

  func start(root: URL, catalog: Bool, completion: @escaping (Bool) -> Void) {
    self.catalog = catalog
    self.sandbox = root
    queue.async(flags: .barrier) {
      do {
        let service = try RustIPC()
        try service.start(root: root, catalog: catalog)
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
    queue.async(flags: .barrier) {
      self.rust?.stop()
      self.rust = nil
    }
  }

  // Native read transport for WebKit custom-scheme pages. Only the main
  // bundled document may invoke it, and the scheme task and script bridge
  // share the same Rust route validation and lifetime barriers.
  func userContentController(_ userContentController: WKUserContentController,
      didReceive message: WKScriptMessage, replyHandler: @escaping (Any?, String?) -> Void) {
    guard !closed, pendingReads < 8, message.name == "openBookRead",
          message.frameInfo.isMainFrame,
          IPCRoute.allowedNavigation(message.frameInfo.request.url),
          let body = message.body as? [String: Any],
          let payload = try? IPCRoute.scriptRequest(body, catalog: catalog) else {
      replyHandler(nil, "本机阅读请求不可用")
      return
    }
    let mutation = !["GET", "HEAD"].contains(payload["method"] as? String ?? "")
    if mutation {
      guard !mutationPending, let controller = message.webView?.window?.rootViewController,
            let segments = payload["path"] as? [String],
            let method = payload["method"] as? String else {
        replyHandler(nil, "已有操作等待确认"); return
      }
      let transfer = segments.count == 6 && segments[1] == "transfer"
      if transfer && (segments[5] != "finish" || segments[2] != "zip") {
        mutationPending = true
        dispatchScript(payload, mutation: true) { response, error in
          guard segments[5] == "finish", let reply = response as? [String: Any],
                reply["status"] as? Int == 200 else { replyHandler(response, error); return }
          self.export(segments[3] + "." + segments[2], from: controller) { saved in
            if saved { replyHandler(response, nil) } else { replyHandler(nil, "已取消或无法保存文件") }
          }
        }
        return
      }
      var presenter = controller
      while let presented = presenter.presentedViewController { presenter = presented }
      mutationPending = true
      var detail = (method == "DELETE" ? "移除：" : "获取或更新：") + segments.dropFirst(2).joined(separator: "/")
      if let encoded = payload["body_b64"] as? String,
         let bytes = Data(base64Encoded: encoded),
         let json = (try? JSONSerialization.jsonObject(with: bytes)) as? [String: String],
         let url = json["url"], let name = json["name"] { detail = "添加订阅：" + name + "\n" + url }
      if transfer { detail = "将所选书籍包导入私人书架？" }
      let companion = segments[1] == "ai"
      if companion {
        guard let raw = body["body"] as? String,
              let json = (try? JSONSerialization.jsonObject(with: Data(raw.utf8))) as? [String: Any],
              let llm = json["llm"] as? [String: Any], let url = llm["base_url"] as? String else {
          mutationPending = false; replyHandler(nil, "模型地址无效"); return
        }
        let scope = segments[2] == "test" ? "测试连接" : "问题、会话历史及勾选的阅读内容"
        detail = "发送到 " + url + "\n" + scope + "。使用你的 API 密钥，可能产生费用。"
      }
      let alert = UIAlertController(title: companion ? "确认发送" : "确认书库操作", message: detail, preferredStyle: .alert)
      alert.addAction(UIAlertAction(title: "取消", style: .cancel) { _ in
        self.mutationPending = false; replyHandler(nil, "已取消")
      })
      alert.addAction(UIAlertAction(title: "继续", style: .default) { _ in
        guard !self.closed else { self.mutationPending = false; replyHandler(nil, "本机阅读服务已关闭"); return }
        self.dispatchScript(payload, mutation: true, replyHandler: replyHandler)
      })
      presenter.present(alert, animated: true)
      return
    }
    dispatchScript(payload, mutation: false, replyHandler: replyHandler)
  }

  private func dispatchScript(_ payload: [String: Any], mutation: Bool,
      replyHandler: @escaping (Any?, String?) -> Void) {
    pendingReads += 1
    queue.async {
      let result: [String: Any]?
      do {
        guard let rust = self.rust else { throw IPCFailure.notStarted }
        let response = try rust.request(payload, mutation: mutation)
        guard let status = response["status"] as? Int, (200...599).contains(status),
              !(300...399).contains(status),
              let headers = response["headers"] as? [String: String],
              let encoded = response["body_b64"] as? String,
              encoded.utf8.count <= 5_592_408 else { throw IPCFailure.invalidResponse }
        // Expose only response metadata the shared reader consumes; never
        // process cookies, redirects, or caller-controlled response headers.
        let allowed = headers.filter { ["content-type", "cache-control", "x-openbook-registry", "x-openbook-registry-time",
          "x-content-type-options", "content-disposition", "x-chapter-revision"]
            .contains($0.key.lowercased()) }
        result = ["status": status, "headers": allowed, "body_b64": encoded]
      } catch {
        result = nil
      }
      DispatchQueue.main.async {
        self.pendingReads -= 1
        if mutation { self.mutationPending = false }
        if let result, !self.closed { replyHandler(result, nil) }
        else { replyHandler(nil, "本机阅读请求失败") }
      }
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
        let payload: [String: Any]
        if self.catalog, let url = request.url, IPCRoute.allowedOrigin(url),
           let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
           parts.percentEncodedPath.hasPrefix("/api/libraries/"),
           parts.percentEncodedPath.hasSuffix("/cover"), request.httpBody == nil,
           request.httpBodyStream == nil, let method = request.httpMethod, ["GET", "HEAD"].contains(method) {
          payload = try IPCRoute.scriptRequest(["method": method, "path": parts.percentEncodedPath + (parts.percentEncodedQuery.map { "?" + $0 } ?? "")], catalog: true)
        } else { payload = try IPCRoute.request(request) }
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

private final class OpenBookIPCView: NSObject, WKUIDelegate, WKNavigationDelegate {
  private let container: UIView
  private let status = UILabel()
  private let handler = IPCSchemeHandler()
  private var webView: WKWebView?

  init(frame: CGRect) {
    container = UIView(frame: frame)
    super.init()
    status.text = "正在打开书架…"
    status.textAlignment = .center
    status.numberOfLines = 0
    status.frame = container.bounds
    status.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    container.addSubview(status)

    guard let support = FileManager.default.urls(for: .applicationSupportDirectory,
      in: .userDomainMask).first else { fail(); return }
    var root = support.appendingPathComponent("openbook-native", isDirectory: true)
    do {
      try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
      guard try root.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink == false
        else { fail(); return }
      var values = URLResourceValues()
      values.isExcludedFromBackup = true
      try root.setResourceValues(values)
    } catch { fail(); return }
    handler.start(root: root, catalog: true) { [weak self] ok in
      guard let self else { return }
      guard ok else { self.fail(); return }
      self.configure()
    }
  }

  func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
    webView.reload()
  }

  func webView(_ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String,
               initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping (Bool) -> Void) {
    guard frame.isMainFrame, IPCRoute.allowedNavigation(frame.request.url),
          let controller = webView.window?.rootViewController, controller.presentedViewController == nil
      else { completionHandler(false); return }
    let alert = UIAlertController(title: nil, message: message, preferredStyle: .alert)
    alert.addAction(UIAlertAction(title: "取消", style: .cancel) { _ in completionHandler(false) })
    alert.addAction(UIAlertAction(title: "确认", style: .default) { _ in completionHandler(true) })
    controller.present(alert, animated: true)
  }

  private func configure() {
    let config = WKWebViewConfiguration()
    config.setURLSchemeHandler(handler, forURLScheme: "openbook-app")
    config.websiteDataStore = .default()
    config.userContentController.addScriptMessageHandler(handler, contentWorld: .page, name: "openBookRead")
    // Prevent outgoing ordinary network requests independently of CSP.
    let rules = """
      [
        {"trigger":{"url-filter":"^http://"},"action":{"type":"block"}},
        {"trigger":{"url-filter":"^https://"},"action":{"type":"block"}},
        {"trigger":{"url-filter":"^ws://"},"action":{"type":"block"}},
        {"trigger":{"url-filter":"^wss://"},"action":{"type":"block"}},
        {"trigger":{"url-filter":"^file://"},"action":{"type":"block"}}
      ]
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
        webView.uiDelegate = self
        self.webView = webView
        self.status.removeFromSuperview()
        self.container.addSubview(webView)
        webView.load(URLRequest(url: IPCRoute.home))
      }
    }
  }

  private func fail() {
    handler.close()
    webView?.configuration.userContentController.removeScriptMessageHandler(forName: "openBookRead", contentWorld: .page)
    webView?.stopLoading()
    webView?.removeFromSuperview()
    webView = nil
    status.text = "本机书库启动失败。"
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

  deinit {
    webView?.configuration.userContentController.removeScriptMessageHandler(forName: "openBookRead", contentWorld: .page)
    handler.close()
  }
}

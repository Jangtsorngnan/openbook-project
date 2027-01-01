package dev.openbook.openbook_mobile

import android.app.AlertDialog
import kotlin.concurrent.read
import kotlin.concurrent.write
import androidx.webkit.JavaScriptReplyProxy
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.widget.FrameLayout
import android.view.ViewGroup
import java.util.concurrent.Executors
import android.webkit.CookieManager
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.TextView
import android.view.View
import android.util.Base64
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.io.File
import java.util.Locale

// Origin-scoped typed bridge, no TCP listener. The gate has one active isolated root.
internal object IpcNative {
    private val access = java.util.concurrent.locks.ReentrantReadWriteLock()
    private var active = false
    private var loaded = false
    private var owner: Any? = null

    private external fun startCore(root: ByteArray, catalog: Boolean): ByteArray?
    private external fun requestCore(request: ByteArray, mutation: Boolean): ByteArray?
    private external fun healthCore(): Boolean
    private external fun stopCore(): Boolean

    fun start(root: File, token: Any, catalog: Boolean): Boolean = access.write {
        if (active) {
            android.util.Log.w("OpenBookNative", "start rejected: already active")
            return@write false
        }
        try {
            if (!loaded) {
                System.loadLibrary("openbook_ipc_jni")
                loaded = true
            }
            val parsed = startCore(root.path.toByteArray(Charsets.UTF_8), catalog)
                ?.let { JSONObject(it.toString(Charsets.UTF_8)) }
            active = parsed?.optBoolean("ok") == true
            if (!active) {
                val error = parsed?.optString("error")
                // Only fixed Rust startup labels, never raw paths or payloads.
                val known = setOf("missing sandbox", "invalid UTF8 sandbox", "sandbox must be absolute", "adapter unavailable", "adapter already started", "runtime startup failed", "bundled UI unavailable", "sandbox init failed", "staging unavailable", "native adapter panic")
                android.util.Log.e("OpenBookNative", "core start failed: " + if (error in known) error else "unknown response")
            }
            if (active && !healthCore()) {
                android.util.Log.e("OpenBookNative", "core health check failed")
                stopCore()
                active = false
            }
            if (active) {
                owner = token
                android.util.Log.i("OpenBookNative", "core started")
            }
            active
        } catch (e: Exception) {
            android.util.Log.e("OpenBookNative", "core start exception: " + e.javaClass.simpleName)
            false
        } catch (e: LinkageError) {
            android.util.Log.e("OpenBookNative", "core link exception: " + e.javaClass.simpleName)
            false
        }
    }

    fun request(payload: JSONObject, token: Any, mutation: Boolean = false): JSONObject? = access.read {
        if (!active || owner !== token) return@read null
        try {
            val bytes = requestCore(payload.toString().toByteArray(Charsets.UTF_8), mutation)
                ?: return null
            if (bytes.size > 6 * 1024 * 1024) return null
            JSONObject(bytes.toString(Charsets.UTF_8))
        } catch (_: Exception) {
            null
        }
    }

    fun stop(token: Any): Unit = access.write {
        if (!active || owner !== token) return@write
        try {
            stopCore()
            Unit
        } finally {
            active = false
            owner = null
        }
    }
}

internal object IpcWebGate {
    const val host = "appassets.androidplatform.net"
    const val origin = "https://$host"

    fun isLocal(uri: Uri): Boolean =
        uri.scheme == "https" && uri.host == host &&
            uri.userInfo == null && (uri.port == -1 || uri.port == 443) &&
            uri.encodedAuthority in listOf(host, "$host:443")

    fun isNavigation(uri: Uri): Boolean =
        isLocal(uri) && uri.encodedPath == "/" && !uri.hasQueryParameter()

    private fun Uri.hasQueryParameter(): Boolean = encodedQuery != null

    // A typed, decoded path, never arbitrary HTTP or a filesystem path.
    fun request(uri: Uri, method: String): JSONObject? {
        if (!isLocal(uri) || method !in listOf("GET", "HEAD") ||
            uri.toString().length > 8192) return null
        val encodedPath = uri.encodedPath ?: return null
        if (!encodedPath.startsWith("/") || encodedPath.contains("//")) return null
        val parts = uri.pathSegments
        if (parts.size > 8 || parts.any { part ->
                part.length > 1024 || part.isEmpty() || part == "." || part == ".." ||
                    part.any { c -> c == '/' || c == '\\' || c == '%' ||
                        c.code < 32 || c.code == 127 }
            }) return null
        val payload = JSONObject().put("method", method)
            .put("path", JSONArray(parts))
        // Cache-busting ?v=... is harmless for static files; it is not dispatched.
        val names = uri.queryParameterNames
        if (parts.firstOrNull() == "web") {
            if (names.any { it != "v" } || uri.getQueryParameters("v").size > 1) return null
        } else {
            if (names.any { it != "edition" }) return null
            val editions = uri.getQueryParameters("edition")
            if (editions.size > 1) return null
            editions.firstOrNull()?.let {
                if (it.length > 100 || it.any { c ->
                        c == '/' || c == '\\' || c == '%' || c.code < 32
                    } || it == "." || it == "..") return null
                payload.put("edition", it)
            }
        }
        return payload
    }

    data class BridgeCall(val id: String, val payload: JSONObject, val summary: String?, val export: String? = null)

    // Only the main document may request typed /api reads. Native confirmation
    // uses the exact validated path/body before it calls the mutation ABI.
    fun bridgeCall(raw: String, catalog: Boolean): BridgeCall? {
        return try {
            if (raw.toByteArray(Charsets.UTF_8).size > 1024 * 1024) return null
            val envelope = JSONObject(raw)
            if (envelope.keys().asSequence().any { it !in setOf("id", "path", "method", "body") }) return null
            val id = envelope.get("id") as? String ?: return null
            if (id.length !in 1..100 || id.any { it.code < 32 }) return null
            val path = envelope.get("path") as? String ?: return null
            val method = envelope.get("method") as? String ?: return null
            val mutation = method in setOf("POST", "DELETE")
            if (method !in setOf("GET", "HEAD", "POST", "DELETE") || mutation && !catalog) return null
            if (!path.startsWith("/api/") || path.length > 8192 ||
                path.any { it == '#' || it == '\\' || it.code < 32 }) return null
            val uri = Uri.parse(origin + path)
            if (!isLocal(uri) || uri.encodedPath?.contains("//") != false) return null
            val parts = uri.pathSegments
            if (parts.size !in 2..6 || parts.any { part ->
                    part.isEmpty() || part.length > 180 || part == "." || part == ".." ||
                        part.any { it == '/' || it == '\\' || it == '%' || it == '?' || it == '#' || it.code < 32 || it.code == 127 }
                }) return null
            val out = JSONObject().put("method", method).put("path", JSONArray(parts))
            val names = uri.queryParameterNames
            if (names.any { uri.getQueryParameters(it).size != 1 }) return null
            if (mutation) {
                if (names.isNotEmpty()) return null
                if (method == "POST" && parts.size == 3 && parts[1] == "ai" && parts[2] in setOf("chat", "test")) {
                    val body = envelope.get("body") as? String ?: return null
                    val bytes = body.toByteArray(Charsets.UTF_8)
                    if (bytes.size > 65536) return null
                    val url = JSONObject(body).getJSONObject("llm").getString("base_url")
                    if (!url.matches(Regex("https://[A-Za-z0-9.:-]+(/[A-Za-z0-9._/-]*)?")) || url.length > 500) return null
                    val scope = if (parts[2] == "test") "测试连接" else "问题、会话历史及勾选的阅读内容"
                    out.put("body_b64", Base64.encodeToString(bytes, Base64.NO_WRAP))
                    return BridgeCall(id, out, "发送到 $url\n$scope。使用你的 API 密钥，可能产生费用。")
                }
                if (method == "POST" && parts.size == 6 && parts[1] == "transfer") {
                    val ext = parts[2]
                    if (ext !in setOf("zip", "json", "docx") || !parts[3].matches(Regex("[a-f0-9]{32}")) ||
                        (parts[4].toLongOrNull() ?: return null) !in 1L..167772160L) return null
                    if (parts[5] == "finish") {
                        if (envelope.has("body")) return null
                        return if (ext == "zip") BridgeCall(id, out, "将所选书籍包导入私人书架？")
                        else BridgeCall(id, out, null, parts[3] + "." + ext)
                    }
                    if ((parts[5].toLongOrNull() ?: return null) !in 0L..167772160L) return null
                    val data = envelope.get("body") as? String ?: return null
                    if (data.length !in 1..65536) return null
                    return BridgeCall(id, out.put("body_b64", data), null)
                }
                val source = Regex("[a-f0-9]{64}")
                val validSource = parts.getOrNull(2)?.matches(source) == true
                val validCopy = parts.getOrNull(3)?.matches(Regex("r[a-f0-9]{64}")) == true
                val lib = parts.take(2) == listOf("api", "libraries")
                val add = method == "POST" && lib && parts.size == 2
                val refresh = method == "POST" && lib && validSource && parts.size == 4 && parts[3] == "catalog"
                val download = method == "POST" && lib && validSource && parts.size == 5 && parts[3] == "books"
                val remove = method == "DELETE" && lib && (
                    parts.size == 3 && (validSource || parts[2] == "catalogs") ||
                    parts.size == 4 && (validSource && parts[3] == "catalog" || parts[2] == "copies" && validCopy))
                if (!add && !refresh && !download && !remove) return null
                var body = if (envelope.has("body") && !envelope.isNull("body")) envelope.get("body") as? String ?: return null else ""
                if (body.toByteArray(Charsets.UTF_8).size > 512 * 1024) return null
                if (add || download) {
                    val fields = JSONObject(body)
                    val allowed = if (add) setOf("name", "url") else setOf("revision")
                    if (fields.keys().asSequence().any { it !in allowed } ||
                        allowed.any { fields.opt(it) !is String }) return null
                    if (add && (fields.getString("name").length > 200 ||
                        fields.getString("url").length > 2048 ||
                        !fields.getString("url").startsWith("https://"))) return null
                    if (download && !fields.getString("revision").matches(source)) return null
                    body = fields.toString()
                } else if (body.isNotEmpty()) return null
                if (body.isNotEmpty()) out.put("body_b64", Base64.encodeToString(body.toByteArray(Charsets.UTF_8), Base64.NO_WRAP))
                val notice = when {
                    add -> JSONObject(body).let { "添加订阅：" + it.getString("name") + "\n" + it.getString("url") }
                    refresh -> "从订阅源刷新目录？\n" + parts[2]
                    download -> "获取或更新：" + parts.last() + "\n来源 " + parts[2]
                    else -> "移除：" + parts.drop(2).joinToString("/")
                }
                BridgeCall(id, out, notice)
            } else {
                if (envelope.has("body") && envelope.opt("body") != "" && !envelope.isNull("body")) return null
                val source = Regex("[a-f0-9]{64}")
                val validSource = parts.getOrNull(2)?.matches(source) == true
                val basic = parts == listOf("api", "books") ||
                    parts[1] == "book" && (
                        parts.size == 3 || parts.size == 4 && parts[3] == "cover" ||
                        parts.size == 5 && parts[3] in setOf("image", "chapter"))
                val catalogQuery = parts.size == 4 && parts[1] == "libraries" && validSource && parts[3] == "catalog"
                val searchQuery = parts == listOf("api", "search")
                val catalogCover = parts.size == 6 && parts[1] == "libraries" && validSource && parts[3] == "books" && parts[5] == "cover"
                val catalogRead = parts == listOf("api", "libraries") || parts == listOf("api", "search", "status") || catalogQuery || searchQuery || catalogCover
                if (!basic && !(catalog && catalogRead)) return null
                val allowed = when {
                    catalog && catalogQuery -> setOf("q", "field", "language", "page")
                    catalog && searchQuery -> setOf("q", "field", "tags", "shelf", "limit", "mode")
                    parts[1] == "book" -> setOf("edition")
                    else -> emptySet()
                }
                if (names.any { it !in allowed }) return null
                val query = JSONObject()
                for (name in names) {
                    val value = uri.getQueryParameter(name) ?: return null
                    if (value.length > 2048 || value.any { it.code < 32 }) return null
                    if (name == "edition") out.put("edition", value) else query.put(name, value)
                }
                if (query.length() != 0) out.put("query", query)
                BridgeCall(id, out, null)
            }
        } catch (_: Exception) { null }
    }

    // Untrusted response cannot redirect or relax origin boundaries.
    private val safeHeaders = mapOf(
        "Cache-Control" to "no-store",
        "X-Content-Type-Options" to "nosniff",
        "Content-Security-Policy" to "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; frame-src 'none'; object-src 'none'; worker-src 'none'; base-uri 'none'; form-action 'none'",
        "Referrer-Policy" to "no-referrer"
    )

    fun reject(status: Int = 403): WebResourceResponse = WebResourceResponse(
        "text/plain", "UTF-8", status, "Blocked", safeHeaders.toMutableMap(),
        ByteArrayInputStream(byteArrayOf())
    )

    fun reply(json: JSONObject?, method: String): WebResourceResponse {
        try {
            if (json?.optBoolean("ok") != true) return reject(404)
            val result = json.getJSONObject("result")
            val status = result.getInt("status")
            if (status !in 200..599 || status in 300..399) return reject(502)
            val headers = result.getJSONObject("headers")
            val typeKey = headers.keys().asSequence()
                .firstOrNull { it.equals("content-type", ignoreCase = true) }
            val type = typeKey?.let { headers.optString(it) } ?: "application/octet-stream"
            if (type.length > 160 || type.any { it == '\r' || it == '\n' }) return reject(502)
            val mime = type.substringBefore(';').trim().lowercase(Locale.ROOT)
            val encoding = if (mime.startsWith("text/") ||
                mime == "application/json" || mime == "application/javascript" ||
                mime == "image/svg+xml") "UTF-8" else null
            val raw = result.getString("body_b64")
            if (raw.length > ((4 * 1024 * 1024 + 2) / 3) * 4) return reject(502)
            val body = if (method == "HEAD") byteArrayOf() else Base64.decode(raw, Base64.DEFAULT)
            if (body.size > 4 * 1024 * 1024) return reject(502)
            val mergedHeaders = safeHeaders.toMutableMap()
            val cspKey = headers.keys().asSequence()
                .firstOrNull { it.equals("content-security-policy", ignoreCase = true) }
            if (cspKey != null) {
                val coreCsp = headers.optString(cspKey)
                if (coreCsp.length > 4096 || coreCsp.any { it == '\r' || it == '\n' }) return reject(502)
                if (coreCsp.isNotBlank()) {
                    // Both policies are enforced: retain Rust SVG sandbox and
                    // add the platform's independent origin restrictions.
                    mergedHeaders["Content-Security-Policy"] =
                        "$coreCsp, ${safeHeaders["Content-Security-Policy"]}"
                }
            }
            return WebResourceResponse(mime, encoding, status,
                if (status in 200..299) "OK" else "Error",
                mergedHeaders, ByteArrayInputStream(body))
        } catch (_: Exception) {
            return reject(502)
        }
    }
}


@Suppress("DEPRECATION")
internal class IpcWebView(private val context: android.app.Activity, private val root: File, private val catalog: Boolean) {
    companion object {
        // One ordered lifecycle worker owns Rust start/stop, neither blocks UI.
        private val lifecycle = Executors.newSingleThreadExecutor()
        private val readers = Executors.newFixedThreadPool(3)
    }
    val documents = DocumentAccess(context, lifecycle)
    private val rootView = FrameLayout(context)
    private val status = TextView(context).apply { text = "正在打开书架…" }
    private val main = Handler(Looper.getMainLooper())
    private val ownerToken = Any()
    private var web: WebView? = null
    private var consent: AlertDialog? = null
    private var bridgePending = 0
    private var paging = false

    fun page(next: Boolean): Boolean {
        val view = web ?: return false
        if (disposed || !paging || !view.hasWindowFocus()) return false
        val key = if (next) "PageDown" else "PageUp"
        view.evaluateJavascript("document.dispatchEvent(new KeyboardEvent('keydown',{key:'$key',cancelable:true}))", null)
        return true
    }

    fun back(exit: () -> Unit) {
        val view = web ?: return exit()
        view.evaluateJavascript("""
            (() => {
              const dialog = document.querySelector('dialog[open]');
              if (dialog) { dialog.requestClose ? dialog.requestClose() : dialog.close(); return true; }
              if (!document.querySelector('#aiDrawer')?.hidden) { document.querySelector('#aiClose')?.click(); return true; }
              if (document.querySelector('#reader')?.hidden === false) { document.querySelector('#btn-library')?.click(); return true; }
              return false;
            })()
        """.trimIndent()) { handled -> if (!disposed && handled != "true") exit() }
    }
    @Volatile private var disposed = false

    init {
        rootView.addView(status)
        lifecycle.execute {
            if (disposed) return@execute
            val started = IpcNative.start(root, ownerToken, catalog)
            if (disposed) {
                // An owned late start is stopped on this same worker.
                if (started) IpcNative.stop(ownerToken)
                return@execute
            }
            main.post {
                if (disposed) return@post
                if (!started) {
                    status.text = "本机书库启动失败。"
                    return@post
                }
                try {
                    attachWebView()
                } catch (e: Exception) {
                    android.util.Log.e("OpenBookNative", "WebView attach failed: " + e.javaClass.simpleName)
                    detachWebView()
                    status.text = "请更新系统 WebView 后重试。"
                    rootView.removeAllViews()
                    rootView.addView(status)
                    lifecycle.execute { IpcNative.stop(ownerToken) }
                }
            }
        }
    }

    private fun attachWebView() {
        val view = WebView(context)
        web = view
        view.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            allowFileAccess = false
            allowContentAccess = false
            allowFileAccessFromFileURLs = false
            allowUniversalAccessFromFileURLs = false
            setSupportMultipleWindows(false)
            javaScriptCanOpenWindowsAutomatically = false
            mixedContentMode = android.webkit.WebSettings.MIXED_CONTENT_NEVER_ALLOW
            blockNetworkLoads = true
            cacheMode = android.webkit.WebSettings.LOAD_NO_CACHE
        }
        CookieManager.getInstance().setAcceptThirdPartyCookies(view, false)
        attachBridge(view)
        view.webChromeClient = object : WebChromeClient() {
            override fun onShowFileChooser(
                webView: WebView?,
                filePathCallback: ValueCallback<Array<Uri>>?,
                fileChooserParams: FileChooserParams?
            ): Boolean {
                val accepted = fileChooserParams?.acceptTypes.orEmpty().flatMap { it.split(',') }
                    .map { it.trim().lowercase(Locale.ROOT) }.filter { it.isNotEmpty() }.toSet()
                val mimeType = when {
                    accepted.isNotEmpty() && accepted.all { it in setOf(".zip", "application/zip") } -> "application/zip"
                    accepted.isNotEmpty() && accepted.all { it in setOf(".txt", "text/plain") } -> "text/plain"
                    else -> null
                }
                if (filePathCallback != null && webView === web && !disposed && catalog &&
                    webView?.url?.let { IpcWebGate.isNavigation(Uri.parse(it)) } == true &&
                    fileChooserParams != null && fileChooserParams.mode == FileChooserParams.MODE_OPEN &&
                    !fileChooserParams.isCaptureEnabled && mimeType != null
                ) documents.open(filePathCallback, mimeType)
                else filePathCallback?.onReceiveValue(null)
                return true
            }
        }
        view.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean =
                !request.isForMainFrame || !IpcWebGate.isNavigation(request.url)

            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse {
                if (disposed || (request.isForMainFrame && !IpcWebGate.isNavigation(request.url))) return IpcWebGate.reject()
                val payload = try {
                    IpcWebGate.request(request.url, request.method)
                } catch (_: Exception) {
                    null
                } ?: return IpcWebGate.reject()
                return IpcWebGate.reply(IpcNative.request(payload, ownerToken), request.method)
            }
        }
        rootView.removeAllViews()
        rootView.addView(view, FrameLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.MATCH_PARENT
        ))
        view.loadUrl("${IpcWebGate.origin}/")
    }

    private fun attachBridge(view: WebView) {
        // Unsupported old WebView fails closed in catalog mode. Its user must
        // update Android System WebView; ordinary native Flutter is unchanged.
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) {
            if (catalog) error("Origin-scoped WebView messages unavailable")
            return
        }
        WebViewCompat.addWebMessageListener(view, "openBookRead", setOf(IpcWebGate.origin),
            WebViewCompat.WebMessageListener { sender, message, source, isMainFrame, reply ->
                if (disposed || sender !== web || !isMainFrame ||
                    source.toString().trimEnd('/') != IpcWebGate.origin) return@WebMessageListener
                val raw = try { message.data } catch (_: Exception) { null } ?: return@WebMessageListener
                if (raw == "paging:on" || raw == "paging:off") {
                    paging = raw == "paging:on"
                    return@WebMessageListener
                }
                val call = IpcWebGate.bridgeCall(raw, catalog)
                if (call == null) {
                    if (raw.length > 1024 * 1024) return@WebMessageListener
                    val id = try { JSONObject(raw).optString("id").take(100) } catch (_: Exception) { "" }
                    if (id.isNotEmpty()) sendBridge(reply, id, null, "Request blocked")
                    return@WebMessageListener
                }
                if (bridgePending >= 16 || call.summary != null && consent != null) {
                    sendBridge(reply, call.id, null, "Another request is pending")
                    return@WebMessageListener
                }
                if (call.summary == null) {
                    dispatchBridge(call, reply)
                } else {
                    // User sees the actual validated request, never hidden JS labels.
                    try {
                        val dialog = AlertDialog.Builder(context)
                            .setTitle(if (call.summary.startsWith("发送到 ")) "确认发送" else "确认书库操作")
                            .setMessage(call.summary)
                            .setPositiveButton("确认") { _, _ ->
                                if (!disposed && sender === web) dispatchBridge(call, reply)
                            }
                            .setNegativeButton("取消") { _, _ ->
                                sendBridge(reply, call.id, null, "Cancelled")
                            }
                            .setOnCancelListener { sendBridge(reply, call.id, null, "Cancelled") }
                            .create()
                        consent = dialog
                        dialog.setOnDismissListener { if (consent === dialog) consent = null }
                        dialog.show()
                    } catch (_: Exception) {
                        consent = null
                        sendBridge(reply, call.id, null, "Confirmation unavailable")
                    }
                }
            })
    }

    private fun dispatchBridge(call: IpcWebGate.BridgeCall, reply: JavaScriptReplyProxy) {
        bridgePending++
        val mutation = call.payload.getString("method") in setOf("POST", "DELETE")
        val worker = if (mutation) lifecycle else readers
        worker.execute {
            val output = if (disposed) null else IpcNative.request(call.payload, ownerToken, mutation)
            main.post {
                bridgePending--
                if (!disposed && call.export != null && output?.optJSONObject("result")?.optInt("status") == 200) {
                    documents.save(File(root, "transfer/" + call.export)) { saved ->
                        sendBridge(reply, call.id, if (saved) output else null, "已取消或无法保存文件")
                    }
                } else if (!disposed) sendBridge(reply, call.id, output, "IPC request failed")
            }
        }
    }

    private fun sendBridge(reply: JavaScriptReplyProxy, id: String, output: JSONObject?, error: String) {
        if (disposed) return
        val result = JSONObject().put("id", id)
        if (output?.optBoolean("ok") == true && output.optJSONObject("result") != null) result.put("result", output.optJSONObject("result"))
        else result.put("error", error)
        try { reply.postMessage(result.toString()) } catch (_: Exception) { }
    }

    fun getView(): View = rootView

    // Invoked only by platform methods on the main thread.
    private fun detachWebView() {
        val view = web ?: return
        web = null
        documents.cancel()
        consent?.dismiss()
        consent = null
        if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER))
            WebViewCompat.removeWebMessageListener(view, "openBookRead")
        view.stopLoading()
        rootView.removeView(view)
        view.destroy()
    }

    fun dispose() {
        if (disposed) return
        disposed = true
        try {
            detachWebView()
        } finally {
            // Safe even for failed/late starts; only this token may stop its core.
            lifecycle.execute { IpcNative.stop(ownerToken) }
        }
    }
}

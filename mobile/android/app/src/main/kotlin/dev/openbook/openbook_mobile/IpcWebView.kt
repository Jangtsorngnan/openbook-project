package dev.openbook.openbook_mobile

import android.content.Context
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
import io.flutter.plugin.common.StandardMessageCodec
import io.flutter.plugin.platform.PlatformView
import io.flutter.plugin.platform.PlatformViewFactory
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.io.File
import java.util.Locale

// No JavaScript bridge, no TCP listener. The gate has one active synthetic root.
internal object IpcNative {
    private var active = false
    private var loaded = false
    private var owner: Any? = null

    private external fun startCore(root: ByteArray): ByteArray?
    private external fun requestCore(request: ByteArray): ByteArray?
    private external fun healthCore(): Boolean
    private external fun stopCore(): Boolean

    @Synchronized
    fun start(root: File, token: Any): Boolean {
        if (active) return false
        return try {
            if (!loaded) {
                System.loadLibrary("openbook_ipc_jni")
                loaded = true
            }
            val parsed = startCore(root.path.toByteArray(Charsets.UTF_8))
                ?.let { JSONObject(it.toString(Charsets.UTF_8)) }
            active = parsed?.optBoolean("ok") == true
            if (active && !healthCore()) {
                stopCore()
                active = false
            }
            if (active) owner = token
            active
        } catch (_: Exception) {
            false
        } catch (_: LinkageError) {
            false
        }
    }

    @Synchronized
    fun request(payload: JSONObject, token: Any): JSONObject? {
        if (!active || owner !== token) return null
        return try {
            val bytes = requestCore(payload.toString().toByteArray(Charsets.UTF_8))
                ?: return null
            if (bytes.size > 6 * 1024 * 1024) return null
            JSONObject(bytes.toString(Charsets.UTF_8))
        } catch (_: Exception) {
            null
        }
    }

    @Synchronized
    fun stop(token: Any) {
        if (!active || owner !== token) return
        try {
            stopCore()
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

internal class IpcWebViewFactory : PlatformViewFactory(StandardMessageCodec.INSTANCE) {
    override fun create(context: Context, viewId: Int, args: Any?): PlatformView {
        // PathProvider getApplicationSupportDirectory maps to filesDir on Android.
        // A caller cannot point the experiment at old private libraries or arbitrary paths.
        val supplied = (args as? Map<*, *>)?.get("root") as? String
        val expected = try {
            // Android can expose filesDir through a platform-owned alias.
            // Canonicalize that trusted parent, not a caller-provided path.
            val dir = File(context.applicationContext.filesDir.canonicalFile, "openbook-ipc-poc")
            dir.takeIf {
                it.absoluteFile == it.canonicalFile &&
                    it.isDirectory && supplied != null &&
                    File(supplied).canonicalFile == it.canonicalFile
            }
        } catch (_: Exception) {
            null
        }
        if (expected == null) {
            return object : PlatformView {
                private val error = TextView(context).apply {
                    text = "本机 IPC 实验未启动，请使用普通原生版。"
                }
                override fun getView(): View = error
                override fun dispose() {}
            }
        }
        return IpcWebView(context, expected)
    }
}

@Suppress("DEPRECATION")
private class IpcWebView(private val context: Context, root: File) : PlatformView {
    companion object {
        // One ordered lifecycle worker owns Rust start/stop, neither blocks UI.
        private val lifecycle = Executors.newSingleThreadExecutor()
    }
    private val rootView = FrameLayout(context)
    private val status = TextView(context).apply { text = "正在启动本机网页实验…" }
    private val main = Handler(Looper.getMainLooper())
    private val ownerToken = Any()
    private var web: WebView? = null
    @Volatile private var disposed = false

    init {
        rootView.addView(status)
        lifecycle.execute {
            if (disposed) return@execute
            val started = IpcNative.start(root, ownerToken)
            if (disposed) {
                // An owned late start is stopped on this same worker.
                if (started) IpcNative.stop(ownerToken)
                return@execute
            }
            main.post {
                if (disposed) return@post
                if (!started) {
                    status.text = "本机 IPC 实验未启动，请使用普通原生版。"
                    return@post
                }
                try {
                    attachWebView()
                } catch (_: Exception) {
                    detachWebView()
                    status.text = "本机 IPC 实验页面未启动，请使用普通原生版。"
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
        view.webChromeClient = object : WebChromeClient() {
            override fun onShowFileChooser(
                webView: WebView?,
                filePathCallback: ValueCallback<Array<Uri>>?,
                fileChooserParams: FileChooserParams?
            ): Boolean {
                filePathCallback?.onReceiveValue(null)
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

    override fun getView(): View = rootView

    // Invoked only by platform methods on the main thread.
    private fun detachWebView() {
        val view = web ?: return
        web = null
        view.stopLoading()
        rootView.removeView(view)
        view.destroy()
    }

    override fun dispose() {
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

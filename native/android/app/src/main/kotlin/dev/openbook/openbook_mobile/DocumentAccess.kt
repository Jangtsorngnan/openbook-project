package dev.openbook.openbook_mobile

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.webkit.ValueCallback
import java.io.File
import java.util.concurrent.Executor

// System document picker grants access to one user-selected URI. No storage
// permission, persistent grant, file:// fallback or JS-selected destination.
internal class DocumentAccess(private val activity: Activity, private val worker: Executor) {
    private var pending: ((Uri?) -> Unit)? = null
    private val request = 4321

    private fun pick(intent: Intent, done: (Uri?) -> Unit) {
        if (pending != null || activity.isFinishing || activity.isDestroyed) return done(null)
        pending = done
        try {
            activity.startActivityForResult(intent.addCategory(Intent.CATEGORY_OPENABLE), request)
        } catch (_: Exception) { cancel() }
    }

    fun open(callback: ValueCallback<Array<Uri>>, mimeType: String) {
        require(mimeType in setOf("application/zip", "text/plain"))
        pick(Intent(Intent.ACTION_OPEN_DOCUMENT).setType(mimeType)) { uri ->
            callback.onReceiveValue(uri?.let { arrayOf(it) })
        }
    }

    fun save(source: File, done: (Boolean) -> Unit) {
        val type = if (source.extension == "json") "application/json"
            else "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).setType(type)
            .putExtra(Intent.EXTRA_TITLE, "OpenBook." + source.extension)
        pick(intent) { uri ->
            worker.execute {
                val ok = try {
                    if (uri == null) false else {
                        source.inputStream().use { input ->
                            requireNotNull(activity.contentResolver.openOutputStream(uri, "wt")).use { out ->
                                input.copyTo(out) == source.length()
                            }
                        }
                    }
                } catch (_: Exception) { false } finally { source.delete() }
                activity.runOnUiThread { done(ok) }
            }
        }
    }

    fun result(code: Int, result: Int, data: Intent?) {
        if (code != request) return
        val callback = pending
        pending = null
        callback?.invoke(data?.data?.takeIf { result == Activity.RESULT_OK && it.scheme == "content" })
    }

    fun cancel() = result(request, Activity.RESULT_CANCELED, null)
}

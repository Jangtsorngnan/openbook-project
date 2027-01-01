package dev.openbook.openbook_mobile

import android.app.Activity
import android.os.Bundle
import android.view.KeyEvent
import java.io.File

class MainActivity : Activity() {
    private var reader: IpcWebView? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Never take a path, URL or capability from launch intents.
        val root = File(filesDir.canonicalFile, "openbook-ipc-catalog")
        if (root.canonicalFile != root || !(root.isDirectory || root.mkdir())) {
            finish()
            return
        }
        reader = IpcWebView(this, root, true).also { setContentView(it.getView()) }
    }

    private var pagingKey = 0

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        val key = event.keyCode
        if (key == KeyEvent.KEYCODE_VOLUME_UP || key == KeyEvent.KEYCODE_VOLUME_DOWN) {
            if (event.action == KeyEvent.ACTION_DOWN && event.repeatCount == 0 &&
                reader?.page(key == KeyEvent.KEYCODE_VOLUME_DOWN) == true) pagingKey = key
            if (pagingKey == key) {
                if (event.action == KeyEvent.ACTION_UP) pagingKey = 0
                return true
            }
        }
        return super.dispatchKeyEvent(event)
    }

    @Deprecated("Android compatibility callback")
    override fun onBackPressed() {
        reader?.back { finish() } ?: finish()
    }

    override fun onActivityResult(code: Int, result: Int, data: android.content.Intent?) {
        super.onActivityResult(code, result, data)
        reader?.documents?.result(code, result, data)
    }

    override fun onDestroy() {
        reader?.dispose()
        reader = null
        super.onDestroy()
    }
}

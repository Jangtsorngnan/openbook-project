package dev.openbook.openbook_mobile

import android.app.Activity
import android.os.Bundle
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

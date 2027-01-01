package dev.openbook.openbook_mobile

import android.app.Activity
import android.content.Intent
import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.json.JSONTokener
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** Real System WebView + packaged app + Rust bridge, no JS network mocks. */
@RunWith(AndroidJUnit4::class)
class IpcWebRuntimeTest {
    private val inst = InstrumentationRegistry.getInstrumentation()
    private val ctx = inst.targetContext
    private val name = "Runtime fixture"
    private val marker = "真实 WebView 冷启动正文"
    private val origin = "https://appassets.androidplatform.net"
    private val nonce get() = requireNotNull(InstrumentationRegistry.getArguments().getString("gateNonce"))
    private fun fixture() {
        assertTrue("Isolated lab only", ctx.packageName.endsWith(".nativepreview"))
        // A disposable, tiny, synthetic book in the normal local workspace; not a private copy.
        val data = File(ctx.filesDir, "openbook-ipc-catalog/books/runtime-fixture/数据")
        fun put(path: String, content: String) {
            val f = File(data, path)
            f.parentFile!!.mkdirs()
            f.writeText(content, Charsets.UTF_8)
        }
        put("项目.json", """{"schema":2,"title":"$name","author":"Test","edition":"V1","source_language":"en","target_language":"zh","start":"C001","tags":["文学"]}""")
        put("原文/C001.json", """[{"id":"C001-B0001","kind":"heading","level":1,"text":"$name"},{"id":"C001-B0002","kind":"paragraph","text":"Runtime WebView cold-start content"}]""")
        put("译文/zh/V1/C001.json", """{"C001-B0001":"$name","C001-B0002":"$marker"}""")
    }
    private fun launch(): Activity {
        assertTrue(ctx.packageName.endsWith(".nativepreview"))
        val intent = requireNotNull(ctx.packageManager.getLaunchIntentForPackage(ctx.packageName))
        return inst.startActivitySync(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }
    private fun findWeb(v: View): WebView? {
        if (v is WebView) return v
        if (v is ViewGroup) for (n in 0 until v.childCount) findWeb(v.getChildAt(n))?.let { return it }
        return null
    }
    private fun waitFor(what: String, seconds: Long = 60, predicate: () -> Boolean) {
        val until = SystemClock.elapsedRealtime() + seconds * 1000
        while (SystemClock.elapsedRealtime() < until) {
            if (predicate()) return
            SystemClock.sleep(250)
        }
        fail("Timed out: $what")
    }
    private fun web(activity: Activity): WebView {
        var result: WebView? = null
        waitFor("real WebView") {
            inst.runOnMainSync { result = findWeb(activity.window.decorView) }
            result != null
        }
        return requireNotNull(result)
    }
    private fun js(web: WebView, code: String): Any? {
        val latch = CountDownLatch(1)
        var out: String? = null
        inst.runOnMainSync { web.evaluateJavascript(code) { out = it; latch.countDown() } }
        assertTrue("JS evaluation callback", latch.await(10, TimeUnit.SECONDS))
        return JSONTokener(out ?: "null").nextValue()
    }
    private fun async(web: WebView, code: String): JSONObject {
        js(web, """window.__runtimeGateResult=null;
            (async()=>{try{window.__runtimeGateResult=JSON.stringify({ok:true,value:await (async()=>{$code})()});}
            catch(e){window.__runtimeGateResult=JSON.stringify({ok:false,error:String(e)});}})();true""")
        var result: String? = null
        waitFor("asynchronous native JS completion") { result = js(web,"window.__runtimeGateResult") as? String; result != null }
        val decoded = JSONObject(requireNotNull(result))
        assertTrue(decoded.optString("error"), decoded.getBoolean("ok"))
        return decoded
    }
    private fun ready(web: WebView) {
        waitFor("bundled DOM, scripts, native catalog and visible shelves") {
            js(web, """document.readyState==='complete' && location.origin==='$origin' &&
                !!window.OpenBookTransport && typeof nativeCatalogEnabled!=='undefined' &&
                nativeCatalogEnabled && !!document.querySelector('#shelves [data-shelf=local]') &&
                !!document.querySelector('#sourcesButton') && !document.querySelector('#sourcesButton').hidden""") == true
        }
    }
    private fun readFixture(web: WebView) {
        val result = async(web, """const r=await OpenBookTransport.request('/api/books');
            if(!r.ok)throw Error('books HTTP '+r.status);
            const data=await r.json(); if(data.personal_local!==true || data.library_downloads!==true) throw Error('wrong native capability');
            const book=data.books.find(x=>x.title==='$name'); if(!book) throw Error('missing local fixture'); return book.id;""")
        assertTrue(result.getString("value").isNotBlank())
        js(web, """document.querySelector('#shelves [data-shelf=local]').click();true""")
        waitFor("visible local fixture card") {
            js(web, """[...document.querySelectorAll('#grid .book-link')].some(e=>e.getClientRects().length&&e.closest('[data-book-id]')?.textContent.includes('$name'))""") == true
        }
        js(web, """[...document.querySelectorAll('#grid .book-link')].find(e=>e.closest('[data-book-id]')?.textContent.includes('$name')).click();true""")
        waitFor("visible real chapter") {
            js(web, """!!document.querySelector('#reader-wrap #content')?.getClientRects().length &&
                document.querySelector('#reader-wrap #content').textContent.includes('$marker') &&
                !document.querySelector('#reader').hidden""") == true
        }
    }
    private fun assertIsolation(web: WebView) {
        inst.runOnMainSync {
            assertTrue("WebView must refuse ordinary network loads", web.settings.blockNetworkLoads)
            assertFalse("WebView file access disabled", web.settings.allowFileAccess)
            assertFalse("WebView content access disabled", web.settings.allowContentAccess)
        }
        val result=async(web, """let blocked=false;try{await OpenBookTransport.request('/api/admin');}catch{blocked=true;}
            if(!blocked)throw Error('forbidden native route accepted');
            let external=false;const controller=new AbortController();const timer=setTimeout(()=>controller.abort(),5000);try{const r=await fetch('https://external-runtime-gate.invalid/',{signal:controller.signal});external=r.ok;}catch{}finally{clearTimeout(timer);}
            if(external)throw Error('external Web fetch accepted');
            const link=document.createElement('a');link.href='https://external-runtime-gate.invalid/';document.body.append(link);link.click();link.remove();return true;""")
        assertTrue(result.getBoolean("value"))
        SystemClock.sleep(1000)
        assertEquals(origin, js(web, "location.origin"))
    }
    private fun storage(web: WebView, write: Boolean) {
        val quoted = JSONObject.quote(nonce)
        val result = async(web, """const token=$quoted;
            const db=await new Promise((res,rej)=>{const q=indexedDB.open('obl.runtime-gate',1);q.onupgradeneeded=()=>q.result.createObjectStore('probe');q.onerror=()=>rej(q.error);q.onsuccess=()=>res(q.result);});
            if($write){
                localStorage.setItem('obl.runtime-gate',token);
                await new Promise((res,rej)=>{const t=db.transaction('probe','readwrite');t.objectStore('probe').put(token,'marker');t.oncomplete=res;t.onerror=()=>rej(t.error);t.onabort=()=>rej(t.error);});
            }
            const stored=await new Promise((res,rej)=>{const q=db.transaction('probe').objectStore('probe').get('marker');q.onerror=()=>rej(q.error);q.onsuccess=()=>res(q.result);});
            db.close();
            if(stored!==token || localStorage.getItem('obl.runtime-gate')!==token) throw Error('Web storage did not persist');return true;""")
        assertTrue(result.getBoolean("value"))
    }
    @Test fun firstLaunchWritesStorage() {
        fixture()
        val a=launch()
        val w=web(a)
        ready(w)
        readFixture(w)
        storage(w, true)
        assertIsolation(w)
    }
    @Test fun offlineColdStartReadsStorage() {
        // Host script stops the process and disables network between invocations.
        // Do not call fixture(): only existing disk data should be available.
        val w=web(launch())
        ready(w)
        storage(w, false)
        readFixture(w)
        assertIsolation(w)
    }
}

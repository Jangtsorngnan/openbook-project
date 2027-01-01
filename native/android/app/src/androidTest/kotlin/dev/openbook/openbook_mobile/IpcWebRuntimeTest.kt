package dev.openbook.openbook_mobile

import android.app.Activity
import android.content.Intent
import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.uiautomator.*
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
        try {
            waitFor("real WebView") {
                inst.runOnMainSync { result = findWeb(activity.window.decorView) }
                result != null
            }
        } catch (failure: AssertionError) {
            inst.runOnMainSync {
                android.util.Log.e("OpenBookNative", "runtime test launcher: " + activity.javaClass.simpleName + ", finishing=" + activity.isFinishing + ", destroyed=" + activity.isDestroyed)
            }
            throw failure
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
    private fun confirm() {
        val device = UiDevice.getInstance(inst)
        val button = device.wait(Until.findObject(By.res("android", "button1")), 30000)
        assertNotNull("Missing native consent", button)
        assertEquals("确认", button!!.text)
        button.click()
        device.waitForIdle()
    }

    // Pinned, public-domain upstream. Network failures must fail this phase,
    // never silently turn it into a local fixture test.
    private fun acquire(w: WebView) {
        js(w, """document.querySelector('#advancedSearch').open=true;
            document.querySelector('#sourcesButton').click();true""")
        waitFor("subscription controls") {
            js(w, """document.querySelector('#sourcesDialog').open &&
                !document.querySelector('#publicCatalog').hasAttribute('aria-busy')""") == true
        }
        js(w, """document.querySelector('#sourceOptions').open=true;
            var form=document.querySelector('#addSource');
            form.elements.namedItem('name').value='CI public catalog';
            form.elements.namedItem('url').value='https://raw.githubusercontent.com/Jangtsorngnan/openbook-public-library/e3a91571ed650db0f8e785836c8e8a24d3909f8a/catalog.json';
            form.requestSubmit();true""")
        confirm()
        confirm()
        waitFor("catalog cached", 100) {
            js(w, """!document.querySelector('#publicCatalog').hasAttribute('aria-busy') &&
                document.querySelector('#privateSourcePicker').selectedOptions[0].text.includes('CI public catalog')""") == true
        }
        js(w, """document.querySelector('#closeSources').click();
            document.querySelector('#shelves [data-shelf=catalog]').click();true""")
        waitFor("choose source") {
            js(w, """!document.querySelector('#publicCatalog').hasAttribute('aria-busy') &&
                [...document.querySelector('#sourcePicker').options].some(o=>o.text.includes('CI public catalog'))""") == true
        }
        js(w, """(()=>{const picker=document.querySelector('#sourcePicker');
            picker.value=[...picker.options].find(o=>o.text.includes('CI public catalog')).value;
            picker.dispatchEvent(new Event('change'));return true})()""")
        waitFor("pinned public book") {
            js(w, """!!document.querySelector('#catalogBooks button[aria-label="克苏鲁的呼唤 · 获取"]') &&
                !document.querySelector('#publicCatalog').hasAttribute('aria-busy')""") == true
        }
        js(w, """document.querySelector('#catalogBooks button[aria-label="克苏鲁的呼唤 · 获取"]').click();true""")
        confirm()
        waitFor("download persisted", 320) {
            js(w, """!!document.querySelector('#catalogBooks button[aria-label="克苏鲁的呼唤 · 阅读"]') &&
                !document.querySelector('#publicCatalog').hasAttribute('aria-busy')""") == true
        }
        js(w, """document.querySelector('#shelves [data-shelf=local]').click();true""")
    }

    private fun readDownloaded(w: WebView) {
        js(w, """document.querySelector('#shelves [data-shelf=local]').click();true""")
        waitFor("download in private shelf") {
            js(w, """[...document.querySelectorAll('#grid .book-link')].some(e=>e.textContent.includes('克苏鲁的呼唤'))""") == true
        }
        js(w, """[...document.querySelectorAll('#grid .book-link')].find(e=>e.textContent.includes('克苏鲁的呼唤')).click();true""")
        waitFor("real offline book") {
            js(w, """!document.querySelector('#reader').hidden &&
                document.querySelector('#content').innerText.includes('克苏鲁') &&
                location.hash.includes('~private')""") == true
        }
    }

    @Test fun firstLaunchWritesStorage() {
        fixture()
        val a=launch()
        val w=web(a)
        ready(w)
        acquire(w)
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
        readDownloaded(w)
        assertIsolation(w)
        val shot = requireNotNull(inst.uiAutomation.takeScreenshot())
        File(ctx.filesDir, "public-offline.png").outputStream().use {
            assertTrue(shot.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it))
        }
        shot.recycle()
    }

    // These extra phases run only on the disposable emulator after the existing
    // public-offline gate. All files use a per-run name and synthetic contents.
    private val fileTitle = "Runtime document fixture"
    private val fileMarker = "原始系统包译文"
    private val editMarker = "Runtime document draft"
    private val zipName get() = "OpenBook-runtime-${nonce}.zip"

    private fun physicalTap(w: WebView, selector: String) {
        val expr = JSONObject.quote(selector)
        val bounds = JSONObject(js(w, """(()=>{const e=document.querySelector($expr);
            if(!e || !e.getClientRects().length)throw Error('target not visible');
            e.scrollIntoView({block:'center',inline:'center'});
            const r=e.getBoundingClientRect();
            return JSON.stringify({x:r.left+r.width/2,y:r.top+r.height/2,vw:innerWidth});})()""") as String)
        val loc = IntArray(2)
        var width = 0
        inst.runOnMainSync { w.getLocationOnScreen(loc); width = w.width }
        assertTrue(width > 0)
        val scale = width.toDouble() / bounds.getDouble("vw")
        assertTrue(UiDevice.getInstance(inst).click(loc[0] + (bounds.getDouble("x") * scale).toInt(),
            loc[1] + (bounds.getDouble("y") * scale).toInt()))
    }
    private fun documentPicker(): UiDevice {
        val d = UiDevice.getInstance(inst)
        waitFor("system DocumentsUI", 30) {
            d.currentPackageName in setOf("com.google.android.documentsui", "com.android.documentsui")
        }
        return d
    }
    private fun pickerAction(d: UiDevice, what: String, vararg selectors: BySelector, action: (UiObject2) -> Unit) {
        waitFor(what, 30) {
            try {
                val node = selectors.firstNotNullOfOrNull { d.findObject(it) }
                if (node == null) false else { action(node); true }
            } catch (_: StaleObjectException) { false }
        }
        d.waitForIdle()
    }
    private fun downloads(d: UiDevice) {
        // Restrict the match to the system drawer, excluding the same-named toolbar.
        val roots = By.res(java.util.regex.Pattern.compile("""(?:com\.google\.android\.documentsui|com\.android\.documentsui):id/roots_list"""))
        if (!d.hasObject(roots)) {
            pickerAction(d, "open system roots drawer", By.descContains("Show roots"),
                By.descContains("Open navigation drawer")) { it.click() }
        }
        pickerAction(d, "Downloads root in system drawer", By.text("Downloads").hasAncestor(roots)) { it.click() }
    }
    private fun pickZip() {
        val d = documentPicker()
        downloads(d)
        pickerAction(d, "unique synthetic ZIP in system picker", By.text(zipName),
            By.text(zipName.removeSuffix(".zip"))) { it.click() }
        confirm() // existing native consent, never a fabricated activity result.
    }
    private fun openImported(w: WebView, expected: String) {
        js(w, """document.querySelector('#shelves [data-shelf=local]').click();true""")
        waitFor("system-imported book on private shelf") {
            js(w, """[...document.querySelectorAll('#grid .book-link')].some(e=>e.getClientRects().length&&e.textContent.includes('$fileTitle'))""") == true
        }
        js(w, """[...document.querySelectorAll('#grid .book-link')].find(e=>e.textContent.includes('$fileTitle')).click();true""")
        waitFor("system-imported chapter: $expected") {
            js(w, """!document.querySelector('#reader').hidden &&
                document.querySelector('#content').innerText.includes(${JSONObject.quote(expected)})""") == true
        }
    }
    private fun saveDocument(extension: String) {
        val d = documentPicker()
        downloads(d)
        pickerAction(d, "system save filename field", By.clazz("android.widget.EditText")) {
            it.text = "OpenBook-runtime-${nonce}.$extension"
        }
        pickerAction(d, "system save button", By.text(java.util.regex.Pattern.compile("(?i)^save$"))) { it.click() }
        waitFor("return from system save", 30) { d.currentPackageName == ctx.packageName }
    }

    @Test fun systemImportEditAndExport() {
        val w=web(launch())
        ready(w)
        js(w, """document.querySelector('#shelves [data-shelf=local]').click();
            document.querySelector('#advancedSearch').open=true;
            document.querySelector('#sourcesButton').click();true""")
        waitFor("native ZIP entry visible") {
            js(w, """document.querySelector('#sourcesDialog').open &&
                !document.querySelector('#nativeImport').hidden &&
                !document.querySelector('#publicCatalog').hasAttribute('aria-busy')""") == true
        }
        val before = async(w, """return (await (await OpenBookTransport.request('/api/books')).json()).books.map(x=>x.id).sort().join(',');""").getString("value")
        physicalTap(w, "#nativeImport")
        val picker = documentPicker()
        picker.pressBack()
        waitFor("return from cancelled ZIP picker", 30) { picker.currentPackageName == ctx.packageName }
        assertEquals(before, async(w, """return (await (await OpenBookTransport.request('/api/books')).json()).books.map(x=>x.id).sort().join(',');""").getString("value"))
        physicalTap(w, "#nativeImport")
        pickZip()
        waitFor("native ZIP validation and imported status", 90) {
            js(w, """document.querySelector('#copiesStatus').textContent==='已导入私人书架'""") == true
        }
        js(w, "document.querySelector('#closeSources').click();true")
        openImported(w, fileMarker)
        js(w, "document.querySelector('#mode-en').click();true")
        waitFor("reference text") {
            js(w, """document.querySelector('#content').innerText.includes('System package original')""") == true
        }
        js(w, """document.querySelector('#mode-zh').click();
            document.querySelector('#size').click();
            document.querySelector('#preferences button[data-view=desk]').click();
            document.querySelector('#preferences button[aria-label=关闭]').click();true""")
        waitFor("real editable paragraph") {
            js(w, """[...document.querySelectorAll('#content [contenteditable=true]')].some(e=>e.innerText.includes('$fileMarker'))""") == true
        }
        js(w, """(()=>{const e=[...document.querySelectorAll('#content [contenteditable=true]')].find(e=>e.innerText.includes('$fileMarker'));
            e.focus();e.textContent='$editMarker';e.dispatchEvent(new InputEvent('input',{bubbles:true,inputType:'insertText',data:'$editMarker'}));e.blur();return true;})()""")
        waitFor("actual reader draft saved") {
            js(w, """Object.entries(localStorage).some(([k,v])=>k.startsWith('obl.edits.')&&v.includes('$editMarker'))""") == true
        }
        js(w, "document.querySelector('#exportDraft').click();true")
        val cancelSave = documentPicker()
        cancelSave.pressBack()
        waitFor("return from cancelled save", 30) { cancelSave.currentPackageName == ctx.packageName }
        waitFor("cancelled save left draft intact and export usable") {
            js(w, """!document.querySelector('#exportDraft').disabled &&
                document.querySelector('#content').innerText.includes('$editMarker')""") == true
        }
        js(w, "document.querySelector('#exportDraft').click();true")
        saveDocument("json")
        waitFor("JSON export completed") { js(w, "!document.querySelector('#exportDraft').disabled") == true }
        js(w, """document.querySelector('#exportWord').click();
            document.querySelector('#word-translation').click();true""")
        saveDocument("docx")
        waitFor("Word export completed") { js(w, "!document.querySelector('#word-dialog').open") == true }
    }

    @Test fun systemImportColdStartKeepsDraft() {
        val w=web(launch())
        ready(w)
        openImported(w, editMarker)
        js(w, "document.querySelector('#mode-en').click();true")
        waitFor("unchanged reference after restart") {
            js(w, """document.querySelector('#content').innerText.includes('System package original')""") == true
        }
        js(w, "document.querySelector('#mode-zh').click();true")
        waitFor("restored edited translation") {
            js(w, """document.querySelector('#content').innerText.includes('$editMarker')""") == true
        }
        val originals = File(ctx.filesDir, "openbook-ipc-catalog/books")
            .walkTopDown().filter { it.isFile && it.name == "C001.json" }
            .map { it.readText(Charsets.UTF_8) }.filter { it.contains(fileMarker) }.toList()
        assertEquals(1, originals.size)
        assertFalse(originals.single().contains(editMarker))
    }

    @Test fun systemTxtImport() {
        val w=web(launch()); ready(w)
        val title="OpenBook-plain-${nonce}"
        val file="$title.txt"
        val marker="离线TXT正文验证"
        js(w,"""document.querySelector('#shelves [data-shelf=local]').click();
            document.querySelector('#advancedSearch').open=true;
            document.querySelector('#sourcesButton').click();true""")
        waitFor("TXT panel") { js(w,"""document.querySelector('#sourcesDialog').open &&
            !document.querySelector('#importWork').hidden &&
            !document.querySelector('#publicCatalog').hasAttribute('aria-busy')""") == true }
        js(w,"document.querySelector('#importWork').open=true;true")
        fun count() = async(w,"""return (await (await OpenBookTransport.request('/api/books')).json())
            .books.filter(x=>x.title===${JSONObject.quote(title)}).length;""").getInt("value")
        assertEquals(0,count())
        physicalTap(w,"#importWork .work-local label")
        val cancelled=documentPicker(); cancelled.pressBack()
        waitFor("cancelled TXT picker") { cancelled.currentPackageName == ctx.packageName }
        assertEquals(0,count())
        physicalTap(w,"#importWork .work-local label")
        val picker=documentPicker(); downloads(picker)
        pickerAction(picker,"synthetic TXT",By.text(file),By.text(title)){it.click()}
        waitFor("plain text preview") { js(w,"""!document.querySelector('#workPreview').hidden &&
            document.querySelector('#workPreview p').textContent.includes('$marker')""") == true }
        assertEquals(0,count())
        physicalTap(w,"#saveWork")
        val device=UiDevice.getInstance(inst)
        pickerAction(device,"actual native refusal",By.res("android","button2")) {
            assertEquals("取消",it.text);it.click()
        }
        waitFor("cancelled TXT import left preview usable") { js(w,"""!document.querySelector('#saveWork').disabled &&
            document.querySelector('#workStatus').textContent==='Cancelled'""") == true }
        assertEquals(0,count())
        physicalTap(w,"#saveWork"); confirm()
        waitFor("imported plaintext") { js(w,"document.querySelector('#workStatus').textContent==='已导入私人书架'") == true }
        assertEquals(1,count())
        js(w,"""document.querySelector('#closeSources').click();
            document.querySelector('#shelves [data-shelf=local]').click();true""")
        waitFor("TXT private card") { js(w,"""[...document.querySelectorAll('#grid .book-link')]
            .some(e=>e.textContent.includes('$title'))""") == true }
        js(w,"""[...document.querySelectorAll('#grid .book-link')].find(e=>e.textContent.includes('$title')).click();true""")
        waitFor("TXT reader loaded") { js(w,"""!document.querySelector('#reader').hidden &&
            !!document.querySelector('#content .blk,#content .read-cell') &&
            location.hash.includes('~private')""") == true }
        js(w,"""document.querySelector('#size').click();
            document.querySelector('#preferences button[data-view=pure]').click();
            document.querySelector('#preferences button[aria-label=关闭]').click();true""")
        waitFor("TXT chapter offline") { js(w,"""!document.querySelector('#reader').hidden &&
            [...document.querySelectorAll('#content .read-cell[data-display=source]')]
                .some(e=>e.getClientRects().length&&e.textContent.includes('$marker')) &&
            location.hash.includes('~private')""") == true }
    }
}

package dev.openbook.openbook_mobile

import android.net.Uri
import android.util.Base64
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class IpcWebGateTest {
    private val origin = IpcWebGate.origin

    @Test fun typedLocalPathsAndVersionQuery() {
        val root = IpcWebGate.request(Uri.parse("$origin/"), "GET")!!
        assertEquals(0, root.getJSONArray("path").length())
        val chapter = IpcWebGate.request(Uri.parse("$origin/api/book/%E4%B9%A6/chapter/C001?edition=V1"), "HEAD")!!
        assertEquals("书", chapter.getJSONArray("path").getString(2))
        assertEquals("V1", chapter.getString("edition"))
        assertEquals("HEAD", chapter.getString("method"))
        val script = IpcWebGate.request(Uri.parse("$origin/web/app.js?v=82"), "GET")!!
        assertFalse(script.has("edition"))
        assertTrue(IpcWebGate.isNavigation(Uri.parse("$origin/#book/test")))
        assertFalse(IpcWebGate.isNavigation(Uri.parse("$origin/web/app.js")))
        assertFalse(IpcWebGate.isNavigation(Uri.parse("$origin/?v=1")))
    }

    @Test fun rejectsOutsideOriginAndPathEscape() {
        val blocked = listOf(
            "http://appassets.androidplatform.net/",
            "https://appassets.androidplatform.net.evil.example/",
            "https://x@appassets.androidplatform.net/",
            "https://appassets.androidplatform.net:8443/",
            "file:///data/local",
            "$origin/api/book/../private",
            "$origin/api/book/%2E%2E/private",
            "$origin/api/book/a%2Fb",
            "$origin/api/book/a%5Cb",
            "$origin/api/book/a%252Fb",
            "$origin//api/books",
            "$origin/api/books?url=https://example.com",
            "$origin/api/book/x/chapter/C001?edition=V1&edition=V2",
            "$origin/web/app.js?v=1&v=2"
        )
        blocked.forEach { assertNull(it, IpcWebGate.request(Uri.parse(it), "GET")) }
        assertNull(IpcWebGate.request(Uri.parse("$origin/api/books"), "POST"))
    }

    @Test fun bridgeRoutesAndMutationConsentPayload() {
        val source = "a".repeat(64)
        fun msg(path: String, method: String = "GET", body: String? = null): String {
            val o = JSONObject().put("id", "r1").put("path", path).put("method", method)
            if (body != null) o.put("body", body)
            return o.toString()
        }
        val read = IpcWebGate.bridgeCall(msg("/api/libraries/$source/catalog?q=book&page=1"), true)!!
        assertEquals("book", read.payload.getJSONObject("query").getString("q"))
        assertNull(read.summary)
        assertNull(IpcWebGate.bridgeCall(msg("/api/libraries/$source/catalog"), false))
        val body = JSONObject().put("name", "Sample").put("url", "https://example.com/catalog.json").toString()
        val mutation = msg("/api/libraries", "POST", body)
        assertNull(IpcWebGate.bridgeCall(mutation, false))
        val write = IpcWebGate.bridgeCall(mutation, true)!!
        assertTrue(write.summary!!.contains("https://example.com/catalog.json"))
        assertEquals(body, Base64.decode(write.payload.getString("body_b64"), Base64.DEFAULT).toString(Charsets.UTF_8))
        listOf("/api/admin", "/api/libraries/$source/catalog?q=a&q=b", "/api/../books",
            "/api/book/a%2Fb", "/api/books?url=https://evil.example", "https://evil.example/api/books")
            .forEach { assertNull(it, IpcWebGate.bridgeCall(msg(it), true)) }
        assertNull(IpcWebGate.bridgeCall(msg("/api/books", "POST", body), true))
        assertNull(IpcWebGate.bridgeCall(msg("/api/libraries", "POST", """{"name":"x","url":"file:///data"}"""), true))
        assertNull(IpcWebGate.request(Uri.parse("$origin/api/libraries"), "POST"))
    }

    @Test fun companionAndDocumentBoundaries() {
        fun post(path: String, body: String? = null): IpcWebGate.BridgeCall? {
            val packet = JSONObject().put("id", "1").put("method", "POST").put("path", path)
            body?.let { packet.put("body", it) }
            return IpcWebGate.bridgeCall(packet.toString(), true)
        }
        val settings = """{"llm":{"base_url":"https://example.invalid/v1","api_key":"fixture"}}"""
        val notice = requireNotNull(post("/api/ai/chat", settings)?.summary)
        assertTrue(notice.contains("https://example.invalid/v1"))
        assertFalse(notice.contains("fixture"))
        assertNull(post("/api/ai/chat", settings.replace("https:", "http:")))
        assertNull(post("/api/ai/deep-research", settings))
        val stream = "a".repeat(32)
        assertNull(post("/api/transfer/json/../2/finish"))
        assertNull(post("/api/transfer/json/$stream/2/finish", "body"))
        assertNotNull(post("/api/transfer/zip/$stream/2/finish")?.summary)
        assertEquals("$stream.json", post("/api/transfer/json/$stream/2/finish")?.export)
    }

    @Test fun replyDoesNotExposeUnsafeHeadersOrRedirects() {
        fun response(status: Int) = JSONObject().put("ok", true)
            .put("result", JSONObject().put("status", status)
                .put("headers", JSONObject()
                    .put("Content-Type", "application/json; charset=utf-8")
                    .put("Access-Control-Allow-Origin", "*")
                    .put("Content-Security-Policy", "sandbox")
                    .put("Set-Cookie", "secret=1")
                    .put("Location", "https://evil.example/"))
                .put("body_b64", Base64.encodeToString("书".toByteArray(), Base64.NO_WRAP)))
        val reply = IpcWebGate.reply(response(200), "GET")
        assertEquals(200, reply.statusCode)
        assertEquals("application/json", reply.mimeType)
        assertFalse(reply.responseHeaders.keys.any { it.equals("Set-Cookie", true) || it.equals("Location", true) })
        assertTrue(reply.responseHeaders["Content-Security-Policy"]!!.contains("frame-src 'none'"))
        assertTrue(reply.responseHeaders["Content-Security-Policy"]!!.startsWith("sandbox,"))
        assertEquals("书", reply.data.readBytes().toString(Charsets.UTF_8))
        assertEquals(0, IpcWebGate.reply(response(200), "HEAD").data.readBytes().size)
        assertEquals(502, IpcWebGate.reply(response(302), "GET").statusCode)
    }
}

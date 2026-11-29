package chat.cipherline.nativeapp.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/**
 * Explicit images (owner decision D3a): viewers NEVER classify. The model lives in the Rust core and is only reachable through the
 * core's send / upload paths; the app's only sender-side call is the Block pre-check. This test is the Android twin of desktop
 * `explicitBlur.wiring.test.ts`: it reads the app's own sources.
 */
class ExplicitWiringTest {
    private val root = listOf(File("src/main/java"), File("app/src/main/java")).first { it.isDirectory }
    // The app's own code; the generated uniffi bindings (src/main/java/uniffi, gitignored) declare every FFI name and are not app code.
    private val sources = root.walkTopDown().filter { it.isFile && it.extension == "kt" && !it.path.contains("/uniffi/") }.toList()

    @Test
    fun noRenderPathCanReachTheSenderSideCheck() {
        // The ONLY place the Block pre-check may be called: the composer's send in ThreadScreen.
        val hits = sources.filter { it.readText().contains("explicitBlockedStaged") }.map { it.name }.toSet()
        assertEquals(setOf("ThreadScreen.kt"), hits)
        // Nothing in the app may call a classifier entry point by any name (there is none in the FFI; this guards against one being added).
        for (f in sources) {
            val t = f.readText()
            for (bad in listOf("explicitClassify", "explicitScore", "classifyImage", "explicitModelLoad")) assertTrue("${f.name} mentions $bad", !t.contains(bad))
        }
    }

    @Test
    fun guardedSurfacesReadTheLabelOnly() {
        val thread = sources.first { it.name == "ThreadScreen.kt" }.readText()
        // Stickers, KLIPY GIFs and attachment pictures are wrapped; the decision comes from Explicit.view (a pure core call on the label).
        assertTrue(thread.contains("ExplicitGuard(explicitView, m.id, \"sticker\""))
        assertTrue(thread.contains("ExplicitGuard(explicitView, m.id, \"GIF\""))
        assertTrue(thread.contains("ExplicitGuard(explicitView, m.id, \"image\""))
        assertTrue(thread.contains("Explicit.view(m.contentJson, serverId, m.conversationId)"))
        val explicit = sources.first { it.name == "Explicit.kt" }.readText()
        // The row fast path: an unlabelled row never calls into the core.
        assertTrue(explicit.contains("if (!contentJson.contains(\"\\\"explicit\\\"\")) return ExplicitViewFfi.SHOW"))
        // The viewer module never touches the sender-side calls.
        assertTrue(!explicit.contains("explicitBlockedStaged"))
    }

    @Test
    fun settingsCardIsInPrivacyAndSafety() {
        val settings = sources.first { it.name == "SettingsScreen.kt" }.readText()
        val privacy = settings.substring(settings.indexOf("private fun PrivacyPane()"))
        assertTrue(privacy.substring(0, privacy.indexOf("// ── 8 Storage")).contains("ExplicitImagesCard()"))
    }
}

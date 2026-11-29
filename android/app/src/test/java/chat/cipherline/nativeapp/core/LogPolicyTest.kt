package chat.cipherline.nativeapp.core

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * security-3 A-1: logcat is readable over adb and these messages name peers, calls and conversations. Every call goes through
 * [ClLog] (a no-op outside the dev-stack build); the platform logger is named in exactly one file. R8 is off in the shipped build, so
 * nothing else would strip a stray `android.util.Log` call.
 */
class LogPolicyTest {
    private fun shippedSources(): List<File> {
        val root = listOf(File("src"), File("app/src")).first { it.isDirectory }
        return root.walkTopDown().filter { f ->
            val p = f.path.replace('\\', '/')
            f.isFile && f.extension == "kt" && f.name != "ClLog.kt" && (p.contains("/main/") || p.contains("/nondev/"))   // src/devstack is compiled into the dev-stack build only
        }.toList()
    }

    @Test fun thereAreSourcesToScan() = org.junit.Assert.assertTrue(shippedSources().size > 100)

    @Test fun noFileOutsideClLogTouchesTheAndroidLogger() {
        val offenders = shippedSources().filter { f ->
            f.readLines().any { l -> val t = l.trimStart(); !t.startsWith("//") && !t.startsWith("*") && l.contains("android.util.Log") }
        }.map { it.path }
        assertEquals("use chat.cipherline.nativeapp.core.ClLog, never android.util.Log: $offenders", emptyList<String>(), offenders)
    }
}

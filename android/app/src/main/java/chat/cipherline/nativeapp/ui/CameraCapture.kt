package chat.cipherline.nativeapp.ui

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.FileProvider
import java.io.File

/**
 * "Take photo". The shot goes to `cache/camera/` (its own folder: `Core.open` wipes `cache/shared/` at every process start, and the
 * camera app routinely gets this process killed while it is in front, so the restart must not delete the photo that was just taken).
 * The pending file NAME is kept in `rememberSaveable` (survives activity recreation and process death); it used to be a plain local
 * `var` captured by the result callback, which the launcher swaps for the LATEST composition's copy (always null) as soon as the
 * screen recomposes while the camera is open, so a good photo was silently dropped.
 */
object CameraCapture {
    const val DIR = "camera"
    private const val PREFIX = "photo-"
    private const val STALE_MS = 60 * 60_000L

    fun dir(cacheDir: File) = File(cacheDir, DIR)

    /** A fresh, not-yet-existing file for the camera to write into. */
    fun newFile(cacheDir: File, now: Long = System.currentTimeMillis()): File {
        val d = dir(cacheDir).apply { mkdirs() }
        var f = File(d, "$PREFIX$now.jpg")
        var n = 1
        while (f.exists()) f = File(d, "$PREFIX$now-${n++}.jpg")
        return f
    }

    /** The file named by a saved pending name, or null when the name is absent or tries to leave the folder. */
    fun resolve(cacheDir: File, name: String?): File? {
        if (name.isNullOrBlank() || name != File(name).name || !name.startsWith(PREFIX)) return null
        return File(dir(cacheDir), name)
    }

    /** What to do with the camera's answer: hand the photo on only when the camera said yes AND really wrote bytes. */
    fun accept(ok: Boolean, file: File?): Boolean = ok && file != null && file.isFile && file.length() > 0

    /** Delete shots older than an hour (an abandoned capture, or a photo that was staged and sent long ago). */
    fun sweep(cacheDir: File, now: Long = System.currentTimeMillis()) {
        dir(cacheDir).listFiles()?.forEach { if (now - it.lastModified() >= STALE_MS) it.delete() }
    }
}

/** A launcher for the camera: asks for CAMERA once, takes a photo into the app cache, hands back its Uri. */
@Composable
fun rememberCameraCapture(onPhoto: (Uri) -> Unit): () -> Unit {
    val context = LocalContext.current
    var pendingName by rememberSaveable { mutableStateOf<String?>(null) }
    val take = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { ok ->
        val f = CameraCapture.resolve(context.cacheDir, pendingName)
        pendingName = null
        if (CameraCapture.accept(ok, f)) onPhoto(FileProvider.getUriForFile(context, "${context.packageName}.files", f!!))
        else f?.delete()
    }
    fun launchCamera() {
        val f = CameraCapture.newFile(context.cacheDir)
        pendingName = f.name
        take.launch(FileProvider.getUriForFile(context, "${context.packageName}.files", f))
    }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted -> if (granted) launchCamera() }
    return {
        if (androidx.core.content.ContextCompat.checkSelfPermission(context, android.Manifest.permission.CAMERA) == android.content.pm.PackageManager.PERMISSION_GRANTED) launchCamera()
        else permission.launch(android.Manifest.permission.CAMERA)
    }
}

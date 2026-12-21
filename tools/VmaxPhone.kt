package com.vmax.app

import android.app.Activity
import android.app.PictureInPictureParams
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.util.Rational
import android.webkit.WebView
import androidx.activity.ComponentActivity
import java.io.File

/** Phone features a stream uses: the small floating window, the clipboard and the gallery. */
object VmaxPhone {
    private var listening = false

    private fun params(auto: Boolean) = PictureInPictureParams.Builder()
        .setAspectRatio(Rational(16, 9))
        .apply { if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) setAutoEnterEnabled(auto) }
        .build()

    /** Going home during a stream keeps it in a small window (by itself from Android 12). Main thread only. */
    @JvmStatic
    fun setStreaming(activity: Activity, webView: WebView, active: Boolean) {
        if (!activity.packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE)) return
        runCatching { activity.setPictureInPictureParams(params(active)) }
        if (listening || activity !is ComponentActivity) return
        listening = true
        activity.addOnPictureInPictureModeChangedListener { change ->
            val small = change.isInPictureInPictureMode
            // Android pauses the app behind the small window, and with it the page that places the video.
            if (small) webView.post { webView.onResume() }
            webView.evaluateJavascript("document.documentElement.classList.toggle('vmax-small-window',$small)", null)
        }
    }

    @JvmStatic
    fun enterSmallWindow(activity: Activity): Boolean =
        activity.packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE) &&
            runCatching { activity.enterPictureInPictureMode(params(true)) }.getOrDefault(false)

    private fun clipboard(activity: Activity) =
        activity.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager

    /**
     * Changes with every copy; 0 while Android hides the clipboard, as it does behind other apps.
     * Reading only this does not make Android announce that the app read the clipboard.
     */
    @JvmStatic
    fun clipboardStamp(activity: Activity): Long =
        if (!activity.hasWindowFocus()) 0 else clipboard(activity).primaryClipDescription?.timestamp ?: 0

    /** Copied text, or null for anything else and for what a password manager marked. */
    @JvmStatic
    fun readClipboard(activity: Activity): String? {
        val manager = clipboard(activity)
        val about = manager.primaryClipDescription ?: return null
        // The constant's own name needs Android 13; password managers set it on older versions too.
        if (about.extras?.getBoolean("android.content.extra.IS_SENSITIVE") == true) return null
        if (!about.hasMimeType(ClipDescription.MIMETYPE_TEXT_PLAIN) && !about.hasMimeType(ClipDescription.MIMETYPE_TEXT_HTML)) return null
        return manager.primaryClip?.getItemAt(0)?.text?.toString()
    }

    @JvmStatic
    fun writeClipboard(activity: Activity, text: String) {
        clipboard(activity).setPrimaryClip(ClipData.newPlainText("Desklasso", text))
    }

    /** Moves a finished file from the app's own folder to the gallery. Before Android 10 it stays there. */
    @JvmStatic
    fun toGallery(activity: Activity, path: String, mime: String): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return false
        val file = File(path)
        val video = mime.startsWith("video/")
        val folder = if (video) Environment.DIRECTORY_MOVIES else Environment.DIRECTORY_PICTURES
        val about = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, file.name)
            put(MediaStore.MediaColumns.MIME_TYPE, mime)
            put(MediaStore.MediaColumns.RELATIVE_PATH, "$folder/Desklasso")
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
        val resolver = activity.contentResolver
        val all = if (video) MediaStore.Video.Media.EXTERNAL_CONTENT_URI else MediaStore.Images.Media.EXTERNAL_CONTENT_URI
        val target = resolver.insert(all, about) ?: return false
        return try {
            resolver.openOutputStream(target)!!.use { out -> file.inputStream().use { it.copyTo(out) } }
            resolver.update(target, ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }, null, null)
            file.delete()
            true
        } catch (error: Exception) {
            // The copy in the app's folder is still whole.
            resolver.delete(target, null, null)
            false
        }
    }
}

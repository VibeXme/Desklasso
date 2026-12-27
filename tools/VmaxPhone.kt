package com.vmax.app

import android.Manifest
import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.PictureInPictureParams
import android.app.Service
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Environment
import android.os.IBinder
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

    /** Keeps the microphone on in a voice chat while other apps are in front; Android requires it. */
    class TalkingService : Service() {
        override fun onBind(intent: Intent?): IBinder? = null

        override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
            try {
                getSystemService(NotificationManager::class.java).createNotificationChannel(
                    NotificationChannel("talking", "Voice chat", NotificationManager.IMPORTANCE_LOW),
                )
                val note = Notification.Builder(this, "talking")
                    .setSmallIcon(applicationInfo.icon)
                    .setContentTitle("You are in a Desklasso voice chat")
                    .setContentIntent(packageManager.getLaunchIntentForPackage(packageName)?.let {
                        PendingIntent.getActivity(this, 0, it, PendingIntent.FLAG_IMMUTABLE)
                    })
                    .setOngoing(true)
                    .build()
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    startForeground(2, note, ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE)
                } else {
                    startForeground(2, note)
                }
            } catch (error: Exception) {
                // The voice chat still works while Desklasso is in front.
                android.util.Log.w("Desklasso", "The microphone stops behind other apps", error)
                stopSelf()
            }
            return START_NOT_STICKY
        }

        /** The app's window was closed. */
        override fun onTaskRemoved(rootIntent: Intent?) = stopSelf()
    }

    @JvmStatic
    fun setTalking(activity: Activity, on: Boolean) {
        val app = activity.applicationContext
        val service = Intent(app, TalkingService::class.java)
        // Without the permission Android refuses this kind of service.
        val allowed = app.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
        if (on && allowed) app.startService(service) else app.stopService(service)
    }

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

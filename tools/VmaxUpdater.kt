package com.vmax.app

import android.app.Activity
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageInstaller
import android.os.Build
import android.os.SystemClock
import androidx.core.content.ContextCompat
import androidx.core.content.IntentCompat
import java.io.File
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

/** Gives a downloaded Desklasso update to Android's package installer. */
object VmaxUpdater {
    private const val STATUS = "com.vmax.app.UPDATE_STATUS"

    /**
     * Waits until Android answers, so never call it on the main thread. Returns what went wrong,
     * or nothing. After a successful install Android closes this process.
     */
    @JvmStatic
    fun install(activity: Activity, path: String): String {
        val installer = activity.packageManager.packageInstaller
        val answers = LinkedBlockingQueue<String>()
        val question = AtomicReference<Intent?>()
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) {
                val detail = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)
                when (intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
                    PackageInstaller.STATUS_PENDING_USER_ACTION -> question.set(
                        IntentCompat.getParcelableExtra(intent, Intent.EXTRA_INTENT, Intent::class.java),
                    )
                    PackageInstaller.STATUS_SUCCESS -> answers.offer("")
                    PackageInstaller.STATUS_FAILURE_ABORTED ->
                        answers.offer("The update was not installed. Try again and allow Desklasso to install it.")
                    PackageInstaller.STATUS_FAILURE_CONFLICT -> answers.offer(
                        "Android can't update this copy because the new version is signed with a different key. " +
                            "Uninstall Desklasso, then install the new version from the download page.",
                    )
                    else -> answers.offer("Android could not install the update: $detail")
                }
            }
        }
        ContextCompat.registerReceiver(
            activity, receiver, IntentFilter(STATUS), ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        var session = -1
        try {
            val file = File(path)
            val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
            params.setAppPackageName(activity.packageName)
            params.setSize(file.length())
            // Android may then skip its question, once the person has allowed Desklasso to install apps.
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
            }
            session = installer.createSession(params)
            installer.openSession(session).use { open ->
                open.openWrite("Desklasso", 0, file.length()).use { out ->
                    file.inputStream().use { it.copyTo(out) }
                    open.fsync(out)
                }
                // Android fills in the result, so the intent has to be mutable.
                val mutable = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
                val status = PendingIntent.getBroadcast(
                    activity, session, Intent(STATUS).setPackage(activity.packageName),
                    PendingIntent.FLAG_UPDATE_CURRENT or mutable,
                )
                open.commit(status.intentSender)
            }
            val deadline = SystemClock.elapsedRealtime() + TimeUnit.MINUTES.toMillis(10)
            var asked = false
            var waitingSince = 0L
            while (SystemClock.elapsedRealtime() < deadline) {
                answers.poll(500, TimeUnit.MILLISECONDS)?.let { return it }
                // Android silently blocks its install screen while Desklasso is in the background.
                if (!activity.hasWindowFocus()) {
                    waitingSince = 0L
                    continue
                }
                val screen = question.getAndSet(null)
                if (screen != null) {
                    asked = true
                    waitingSince = 0L
                    activity.runOnUiThread {
                        try {
                            activity.startActivity(screen)
                        } catch (error: Exception) {
                            answers.offer("Android could not show its install screen: ${error.message}")
                        }
                    }
                } else if (asked) {
                    // Back in Desklasso without an answer: the install screen was left.
                    if (waitingSince == 0L) waitingSince = SystemClock.elapsedRealtime()
                    if (SystemClock.elapsedRealtime() - waitingSince > 60_000) break
                }
            }
            installer.abandonSession(session)
            return "The update was not installed. Try again and allow Desklasso to install it."
        } catch (error: Exception) {
            if (session >= 0) runCatching { installer.abandonSession(session) }
            return "Android could not install the update: ${error.message}"
        } finally {
            runCatching { activity.unregisterReceiver(receiver) }
        }
    }
}

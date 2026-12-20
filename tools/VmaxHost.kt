package com.vmax.app

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.Point
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.view.Display
import android.view.Surface
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import androidx.core.content.IntentCompat
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

/**
 * Shares this device's screen (a Chromebook's, including ChromeOS windows) as H.264.
 * The screen draws straight into the encoder; src-tauri/src/commands/host_android.rs decides
 * size, speed and when to pause. Android lets no app control the rest of ChromeOS, so guests watch.
 */
object VmaxHost {
    private const val MIME = MediaFormat.MIMETYPE_VIDEO_AVC
    private const val CHANNEL = "sharing"
    private const val CONSENT = "consent"

    private val main = Handler(Looper.getMainLooper())
    private val answers = LinkedBlockingQueue<String>()
    private var app: Context? = null
    @Volatile private var projection: MediaProjection? = null
    private var screen: VirtualDisplay? = null
    private var encoder: Encoder? = null

    /** Keeps sharing alive while other windows are in front; Android requires it. */
    class SharingService : Service() {
        override fun onBind(intent: Intent?): IBinder? = null

        override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
            try {
                val manager = getSystemService(NotificationManager::class.java)
                manager.createNotificationChannel(
                    NotificationChannel(CHANNEL, "Screen sharing", NotificationManager.IMPORTANCE_LOW),
                )
                val note = Notification.Builder(this, CHANNEL)
                    .setSmallIcon(applicationInfo.icon)
                    .setContentTitle("Desklasso is sharing your screen")
                    .setOngoing(true)
                    .build()
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    startForeground(1, note, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)
                } else {
                    startForeground(1, note)
                }
                val consent = intent?.let { IntentCompat.getParcelableExtra(it, CONSENT, Intent::class.java) }
                    ?: throw IllegalStateException("no permission to share the screen")
                val shared = getSystemService(MediaProjectionManager::class.java)
                    .getMediaProjection(Activity.RESULT_OK, consent)
                    ?: throw IllegalStateException("no screen to share")
                shared.registerCallback(object : MediaProjection.Callback() {
                    // "Stop sharing" in the system's own menu.
                    override fun onStop() {
                        // stopSharing() clears it first, so an old session can't end the next one.
                        if (projection === shared) nativeSharingEnded()
                    }
                }, main)
                projection = shared
                answers.offer("")
            } catch (error: Exception) {
                answers.offer("Screen sharing could not start: ${error.message}")
                stopSelf()
            }
            return START_NOT_STICKY
        }

        /** The app's window was closed. */
        override fun onTaskRemoved(rootIntent: Intent?) = nativeSharingEnded()
    }

    @JvmStatic
    fun isChromebook(activity: Activity): Boolean =
        listOf("org.chromium.arc", "org.chromium.arc.device_management").any(activity.packageManager::hasSystemFeature)

    /**
     * Asks the person which screen to share. Waits for the answer, so never call it on the main
     * thread. Returns what went wrong, or nothing.
     */
    @JvmStatic
    fun startSharing(activity: Activity): String {
        stopSharing()
        app = activity.applicationContext
        answers.clear()
        main.post {
            try {
                val manager = activity.getSystemService(MediaProjectionManager::class.java)
                var launcher: ActivityResultLauncher<Intent>? = null
                launcher = (activity as ComponentActivity).activityResultRegistry.register(
                    "vmax-share-screen", ActivityResultContracts.StartActivityForResult(),
                ) { result ->
                    launcher?.unregister()
                    val consent = result.data
                    if (result.resultCode != Activity.RESULT_OK || consent == null) {
                        answers.offer("Screen sharing was not allowed. Start hosting again and choose Share.")
                    } else {
                        try {
                            ContextCompat.startForegroundService(
                                activity, Intent(activity, SharingService::class.java).putExtra(CONSENT, consent),
                            )
                        } catch (error: Exception) {
                            answers.offer("Screen sharing could not start: ${error.message}")
                        }
                    }
                }
                // Android 14 and later would otherwise offer to share a single app.
                launcher.launch(
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                        manager.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay())
                    } else {
                        manager.createScreenCaptureIntent()
                    },
                )
            } catch (error: Exception) {
                answers.offer("This device can't share its screen: ${error.message}")
            }
        }
        return answers.poll(2, TimeUnit.MINUTES) ?: "Nobody answered the screen sharing question."
    }

    /** Width in the upper 16 bits, height in the lower; 0 when unknown. */
    @JvmStatic
    fun screenSize(): Int {
        val display = app?.getSystemService(DisplayManager::class.java)?.getDisplay(Display.DEFAULT_DISPLAY) ?: return 0
        val size = Point()
        @Suppress("DEPRECATION")
        display.getRealSize(size)
        return (size.x shl 16) or (size.y and 0xffff)
    }

    /** Starts encoding at this size, replacing the encoder before it. Returns its name, or "!" and why not. */
    @JvmStatic
    @Synchronized
    fun startEncoder(width: Int, height: Int, fps: Int, bitrate: Int): String {
        val shared = projection ?: return "!Screen sharing has stopped"
        screen?.surface = null
        encoder?.close()
        encoder = null
        return try {
            val next = Encoder(width, height, fps, bitrate)
            encoder = next
            val density = app?.resources?.displayMetrics?.densityDpi ?: 160
            val current = screen
            // Android 14 and later allow one virtual display per permission, so it is reused.
            if (current == null) {
                screen = shared.createVirtualDisplay(
                    "Desklasso", width, height, density,
                    DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, next.surface, null, main,
                )
            } else {
                current.resize(width, height, density)
                current.surface = next.surface
            }
            next.name
        } catch (error: Exception) {
            encoder?.close()
            encoder = null
            "!${error.message}"
        }
    }

    @JvmStatic
    @Synchronized
    fun setBitrate(bitrate: Int) {
        encoder?.set(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, bitrate)
    }

    /** While paused, pictures are dropped before the encoder, so the next one still decodes. */
    @JvmStatic
    @Synchronized
    fun setPaused(paused: Boolean) {
        encoder?.set(MediaCodec.PARAMETER_KEY_SUSPEND, if (paused) 1 else 0)
    }

    @JvmStatic
    @Synchronized
    fun requestKeyframe() {
        encoder?.set(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0)
    }

    /** A still screen sends nothing; attaching it again makes it draw one more picture. */
    @JvmStatic
    @Synchronized
    fun redraw() {
        val surface = encoder?.surface ?: return
        screen?.surface = null
        screen?.surface = surface
    }

    @JvmStatic
    @Synchronized
    fun stopSharing() {
        screen?.release()
        screen = null
        encoder?.close()
        encoder = null
        val shared = projection
        projection = null
        shared?.stop()
        app?.let { it.stopService(Intent(it, SharingService::class.java)) }
    }

    private class Encoder(private val width: Int, private val height: Int, fps: Int, bitrate: Int) {
        private val codec: MediaCodec
        val surface: Surface
        val name: String
        @Volatile private var closed = false
        private val output: Thread

        init {
            val (opened, input) = open(width, height, fps, bitrate)
            codec = opened
            surface = input
            name = opened.name
            output = Thread({ drain() }, "vmax-host-encoder").apply { start() }
        }

        fun set(key: String, value: Int) {
            // The encoder may have just failed; the output thread reports that.
            runCatching { codec.setParameters(Bundle().apply { putInt(key, value) }) }
        }

        fun close() {
            closed = true
            output.join()
            runCatching { codec.stop() }
            codec.release()
            surface.release()
        }

        private fun drain() {
            val info = MediaCodec.BufferInfo()
            try {
                while (!closed) {
                    val index = codec.dequeueOutputBuffer(info, 20_000)
                    if (index < 0) continue
                    val buffer = codec.getOutputBuffer(index)
                    if (buffer != null && info.size > 0) {
                        val data = ByteArray(info.size)
                        buffer.position(info.offset)
                        buffer.get(data)
                        val took = System.nanoTime() / 1000 - info.presentationTimeUs
                        nativeEncoded(
                            data,
                            info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0,
                            width, height,
                            if (took in 0..1_000_000) took.toInt() else 0,
                        )
                    }
                    codec.releaseOutputBuffer(index, false)
                }
            } catch (error: IllegalStateException) {
                if (!closed) nativeEncoderFailed()
            }
        }

        private companion object {
            /** The first encoder that accepts this size, hardware ones first. */
            fun open(width: Int, height: Int, fps: Int, bitrate: Int): Pair<MediaCodec, Surface> {
                val encoders = MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos
                    .filter { info -> info.isEncoder && info.supportedTypes.any { it.equals(MIME, true) } }
                    .sortedBy { Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && !it.isHardwareAccelerated }
                var problem: Exception? = null
                for (info in encoders) {
                    val able = info.getCapabilitiesForType(MIME)
                    if (able.videoCapabilities?.isSizeSupported(width, height) != true) continue
                    val format = MediaFormat.createVideoFormat(MIME, width, height).apply {
                        setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
                        setInteger(MediaFormat.KEY_BIT_RATE, bitrate)
                        setInteger(MediaFormat.KEY_FRAME_RATE, fps)
                        // Key frames come when a viewer needs one.
                        setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, -1)
                        setInteger(MediaFormat.KEY_PRIORITY, 0)
                        setInteger(MediaFormat.KEY_LATENCY, 1)
                        setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED)
                        setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709)
                        setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO)
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                            setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0)
                            setFloat(MediaFormat.KEY_MAX_FPS_TO_ENCODER, fps.toFloat())
                        }
                        val constant = MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR
                        if (able.encoderCapabilities?.isBitrateModeSupported(constant) == true) {
                            setInteger(MediaFormat.KEY_BITRATE_MODE, constant)
                        }
                    }
                    var codec: MediaCodec? = null
                    var surface: Surface? = null
                    try {
                        codec = MediaCodec.createByCodecName(info.name)
                        codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                        surface = codec.createInputSurface()
                        codec.start()
                        return codec to surface
                    } catch (error: Exception) {
                        problem = error
                        surface?.release()
                        codec?.release()
                    }
                }
                throw problem ?: IllegalStateException("no H.264 encoder takes ${width}x$height")
            }
        }
    }

    @JvmStatic
    private external fun nativeEncoded(data: ByteArray, config: Boolean, width: Int, height: Int, encodeUs: Int)

    @JvmStatic
    private external fun nativeEncoderFailed()

    @JvmStatic
    private external fun nativeSharingEnded()
}

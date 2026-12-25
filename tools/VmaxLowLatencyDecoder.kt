package com.vmax.app

import android.app.Activity
import android.content.Context
import android.graphics.Color
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.provider.Settings
import android.view.Display
import android.view.Gravity
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.WindowManager
import android.webkit.WebView
import android.widget.FrameLayout

object VmaxLowLatencyDecoder {
    private data class Format(val mime: String, val width: Int, val height: Int, val profile: Int)

    private val ui = Handler(Looper.getMainLooper())
    private val outputHandler by lazy {
        Handler(HandlerThread("vmax-mediacodec-output").apply { start() }.looper)
    }
    private var view: SurfaceView? = null
    private var webView: WebView? = null
    private var surface: Surface? = null
    private var decoder: MediaCodec? = null
    private var format: Format? = null
    private var waitingForKeyframe = true
    private var failures = 0
    private data class AccessUnit(val bytes: ByteArray, val pts: Long, val format: Format, val keyframe: Boolean, val arrived: Long)
    // `at`: the System.nanoTime it should reach the screen; 0 for as soon as possible.
    private data class Output(val index: Int, val pts: Long, val at: Long)

    private val inputs = ArrayDeque<Int>()
    // Access units waiting for a MediaCodec input buffer (decoder start can take 100+ ms).
    private val queued = ArrayDeque<AccessUnit>()
    // A backlog of this many frames with no input taken for this long means MediaCodec stopped;
    // long enough to tell, short enough to hide the restart.
    private const val WEDGED_QUEUE = 12
    private const val WEDGED_NS = 150_000_000L
    // A repaired loss or a slow codec start releases many frames at once; the codec then eats
    // them faster than real time, so only a queue it is not taking at all is a wedge.
    private const val MAX_QUEUED = 48
    private var lastInputNs = 0L
    private var inputPosted = false
    private var output: Output? = null
    private val submitPending = Runnable {
        synchronized(this) {
            inputPosted = false
            try {
                submit()
            } catch (error: RuntimeException) {
                recover(error)
            }
        }
    }
    private val renderPending = Runnable {
        synchronized(this) {
            val active = decoder
            if (active != null) {
                try {
                    releaseHeld(active, System.nanoTime())
                } catch (error: RuntimeException) {
                    recover(error)
                }
            }
        }
    }
    private val submitted = LinkedHashMap<Long, Long>()
    // How long each frame in the decoder was kept back on purpose before it.
    private val heldBack = LinkedHashMap<Long, Long>()
    private val released = LinkedHashMap<Long, Long>()
    // Render times (System.nanoTime) of frames handed to SurfaceFlinger ahead of time.
    private val scheduled = ArrayDeque<Long>()
    // Below this a frame is due now; scheduling it would only add a vsync of latency.
    private const val SCHEDULE_MIN_NS = 1_500_000L
    // Frames queued ahead hold codec output buffers; MTK HEVC can stall when it runs short.
    private const val MAX_SCHEDULED = 3
    // Render time given to the newest frame released or held, so the next goes a refresh later.
    private var lastAt = 0L
    private var refreshNs = 16_666_667L
    private var refreshCheckedNs = 0L
    // Wi-Fi power save parks the radio between beacons: tens of ms of jitter, worst on 2.4 GHz.
    private var wifiLock: WifiManager.WifiLock? = null

    /**
     * Adaptive playout, the same rule as the Windows viewer (`Playout` in native_client.rs):
     * show each frame at host time + fastest transit seen + the 95th-percentile lateness,
     * or enough to cover visible stalls seen in two of the last ~8 seconds.
     * A clean link adds nothing. Wi-Fi that bunches frames up gets up to 100 ms, so a late
     * frame and the one after it are not shown back to back (a stutter), or dropped.
     * Lateness is measured after decode, so decoder hiccups are smoothed as well.
     * SurfaceFlinger takes three frames ahead; a longer delay waits before the decoder ([earlyNs]).
     * "Smoothest" covers the worst stall of the last 30 seconds, up to 250 ms.
     */
    private object Playout {
        private const val CLEAN_NS = 2_000_000L
        private const val VISIBLE_NS = 8_000_000L
        private const val MARGIN_NS = 8_000_000L
        /** A stream's first frames take every stall seriously and build the buffer quickly. */
        private const val START = 120
        private const val SECONDS = 8
        private const val LONG_SECONDS = 30
        /** A frame goes to the decoder this long before it is shown, or three frames. */
        private const val DECODE_NS = 25_000_000L
        private const val MOVED = 64
        private const val MOVED_NS = 4_000_000L
        private const val MAX_DELAY_NS = 100_000_000L
        const val SMOOTHEST_NS = 250_000_000L
        private var smoothest = false
        private var baseNs: Long? = null
        // Worst lateness in each of the last seconds of host time, and which second it is.
        private val peaks = LongArray(LONG_SECONDS)
        private val peakSecond = LongArray(LONG_SECONDS) { -1L }
        private var appliedNs = 0L
        private var starting = START
        private var lastPtsUs = 0L
        private var intervalNs = 0L
        private val lateness = LongArray(512)
        private var next = 0
        private var filled = 0

        fun reset() {
            baseNs = null
            peaks.fill(0)
            peakSecond.fill(-1L)
            appliedNs = 0
            starting = START
            lastPtsUs = 0
            intervalNs = 0
            lateness.fill(0)
            next = 0
            filled = 0
        }

        fun observe(nowNs: Long, ptsUs: Long) {
            smoothest = nativeSmoothest()
            val offset = nowNs - ptsUs * 1_000L
            val current = baseNs
            // A new stream or a clock jump of over a second starts over; otherwise creep
            // up so host clock drift cannot leave every frame "late".
            val base = if (current != null && offset >= current && offset - current < 1_000_000_000L) {
                current + maxOf((offset - current) / 512, 1_000L)
            } else {
                offset
            }
            baseNs = base
            val late = maxOf(offset - base, 0L)
            lateness[next] = late
            next = (next + 1) % lateness.size
            filled = minOf(filled + 1, lateness.size)
            val second = ptsUs / 1_000_000L
            val slot = (second % LONG_SECONDS).toInt()
            if (peakSecond[slot] != second) {
                peakSecond[slot] = second
                peaks[slot] = 0
            }
            peaks[slot] = maxOf(peaks[slot], late)
            // A handover makes every frame late by the same amount: the new normal, not jitter.
            if (next % MOVED == 0 && filled >= MOVED) {
                val start = (next + lateness.size - MOVED) % lateness.size
                var moved = Long.MAX_VALUE
                for (i in start until start + MOVED) moved = minOf(moved, lateness[i])
                if (moved > MOVED_NS) {
                    baseNs = base + moved
                    for (i in lateness.indices) lateness[i] = maxOf(lateness[i] - moved, 0L)
                    for (i in peaks.indices) peaks[i] = maxOf(peaks[i] - moved, 0L)
                    appliedNs = maxOf(appliedNs - moved, 0L)
                }
            }
            // Shortest recent frame interval; lost frames only make the gap longer.
            val gap = (ptsUs - lastPtsUs) * 1_000L
            lastPtsUs = ptsUs
            if (gap in 1..200_000_000L) {
                intervalNs = if (intervalNs == 0L) gap else minOf(gap, intervalNs + intervalNs / 64)
            }
            // Approach the target a little per frame: a jump would itself hold or skip a picture.
            val target = delayNs()
            val step = if (starting > 0 || smoothest) 4_000_000L else 1_000_000L
            appliedNs = if (target > appliedNs) minOf(appliedNs + step, target)
            else maxOf(appliedNs - 50_000L, target)
            if (starting > 0) starting--
        }

        fun delayNs(): Long {
            if (smoothest) {
                val worst = worstTwo(LONG_SECONDS).first
                return if (worst > VISIBLE_NS) minOf(worst + MARGIN_NS, SMOOTHEST_NS) else 0
            }
            val recent = lateness.copyOf(filled)
            recent.sort()
            if (starting > 0 && filled >= 4 && recent.last() > VISIBLE_NS) return minOf(recent.last(), MAX_DELAY_NS)
            if (filled < 16) return 0
            val p95 = recent[(filled * 95 + 99) / 100 - 1]
            val recurring = worstTwo(SECONDS).second
            if (recurring > VISIBLE_NS) return minOf(recurring + MARGIN_NS, MAX_DELAY_NS)
            return if (p95 <= CLEAN_NS) 0 else minOf(p95, MAX_DELAY_NS)
        }

        /** The two worst peaks of the last `seconds` seconds, worst first. */
        private fun worstTwo(seconds: Int): Pair<Long, Long> {
            val newest = peakSecond.max()
            var first = 0L
            var next = 0L
            for (i in peaks.indices) {
                if (peakSecond[i] < 0 || peakSecond[i] + seconds <= newest) continue
                if (peaks[i] > first) {
                    next = first
                    first = peaks[i]
                } else {
                    next = maxOf(next, peaks[i])
                }
            }
            return first to next
        }

        /** How long a frame can still wait before it has to go to the decoder; 0 for not at all. */
        fun earlyNs(ptsUs: Long, nowNs: Long): Long {
            val early = (dueNs(ptsUs) ?: return 0) - maxOf(MAX_SCHEDULED * intervalNs(), DECODE_NS) - nowNs
            // Further ahead than any delay is a clock jump or a new stream.
            return if (early in 1..SMOOTHEST_NS) early else 0
        }

        fun dueNs(ptsUs: Long): Long? = baseNs?.let { ptsUs * 1_000L + it + appliedNs }

        fun intervalNs(): Long = if (intervalNs > 0) intervalNs else 16_666_667L
    }

    /**
     * Catch-up rule shared with the desktop viewers (`Cadence` in presenter.rs). Frames that
     * arrive bunched go to SurfaceFlinger one refresh apart, because two in one refresh lose
     * the older one and read as a stutter. Up to two frames of lag are kept; more is worked
     * off by dropping at most one frame in four, or every frame past 100 ms.
     */
    private object Cadence {
        private const val SPREAD = 4
        private const val MAX_LAG_NS = 100_000_000L
        private var sinceDrop = SPREAD

        fun reset() {
            sinceDrop = SPREAD
        }

        fun dropLate(lagNs: Long, intervalNs: Long, newerReady: Boolean): Boolean {
            val drop = newerReady &&
                (lagNs > MAX_LAG_NS || (lagNs > 2 * intervalNs && sinceDrop + 1 >= SPREAD))
            sinceDrop = if (drop) 0 else minOf(sinceDrop + 1, SPREAD)
            return drop
        }
    }
    private val hardwareDecoders by lazy {
        MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.filter {
            !it.isEncoder && if (Build.VERSION.SDK_INT >= 29) {
                it.isHardwareAccelerated
            } else {
                val name = it.name.lowercase()
                !name.startsWith("omx.google.") && !name.startsWith("c2.android.") && !name.startsWith("c2.google.")
            }
        }
    }

    @JvmStatic private external fun nativeSetDecoderActive(active: Boolean)
    @JvmStatic private external fun nativeSetDecoderCapabilities(codecs: Int)
    @JvmStatic private external fun nativeNotifyDecoderReset()
    @JvmStatic private external fun nativeReportVideoSize(width: Int, height: Int)
    @JvmStatic private external fun nativeSmoothest(): Boolean
    @JvmStatic private external fun nativeReportDecoded(decodeUs: Int)
    @JvmStatic private external fun nativeNotifyFrameRendered(renderUs: Int)

    private fun attach(activity: Activity, web: WebView) {
        if (webView === web || activity.isDestroyed || !web.isAttachedToWindow) return
        val root = activity.findViewById<FrameLayout>(android.R.id.content) ?: return
        view?.let { current -> (current.parent as? FrameLayout)?.removeView(current) }
        val target = SurfaceView(activity)
        view = target
        webView = web
        root.setBackgroundColor(Color.BLACK)
        target.importantForAccessibility = SurfaceView.IMPORTANT_FOR_ACCESSIBILITY_NO
        target.holder.addCallback(object : SurfaceHolder.Callback {
            private var registered = false

            override fun surfaceCreated(holder: SurfaceHolder) {
                synchronized(this@VmaxLowLatencyDecoder) {
                    if (view !== target) return
                    surface = holder.surface
                    failures = 0
                    val codecs = runCatching { decoderCapabilities() }.getOrDefault(0)
                    if (codecs == 0) return
                    try {
                        nativeSetDecoderCapabilities(codecs)
                        nativeSetDecoderActive(true)
                        registered = true
                    } catch (error: LinkageError) {
                        surface = null
                        android.util.Log.w("Desklasso", "Native video callbacks unavailable", error)
                    }
                }
            }

            override fun surfaceChanged(holder: SurfaceHolder, pixelFormat: Int, width: Int, height: Int) {}

            override fun surfaceDestroyed(holder: SurfaceHolder) {
                synchronized(this@VmaxLowLatencyDecoder) {
                    if (view !== target) return
                    if (registered) nativeSetDecoderActive(false)
                    registered = false
                    release()
                    surface = null
                }
            }
        })
        target.addOnAttachStateChangeListener(object : android.view.View.OnAttachStateChangeListener {
            override fun onViewAttachedToWindow(v: android.view.View) {}
            override fun onViewDetachedFromWindow(v: android.view.View) {
                if (view === v) {
                    view = null
                    webView = null
                }
            }
        })
        root.addView(target, 0, FrameLayout.LayoutParams(1, 1))
        web.setBackgroundColor(Color.TRANSPARENT)
    }

    /** Fastest mode at the current resolution, within the phone's own refresh limit setting. */
    private fun fastestMode(activity: Activity): Display.Mode? {
        @Suppress("DEPRECATION")
        val display = (if (Build.VERSION.SDK_INT >= 30) activity.display else null)
            ?: activity.windowManager.defaultDisplay ?: return null
        val current = display.mode
        val limit = Settings.System.getFloat(activity.contentResolver, "peak_refresh_rate", 0f)
            .takeIf { it > 0f } ?: Float.MAX_VALUE
        return display.supportedModes
            .filter { it.physicalWidth == current.physicalWidth && it.physicalHeight == current.physicalHeight }
            .filter { it.refreshRate <= limit + 0.5f }
            .maxByOrNull { it.refreshRate }
    }

    /** Called from Rust: the refresh rate the host may stream at. 0 when unknown. */
    @JvmStatic
    fun maxRefreshHz(activity: Activity): Int =
        runCatching { fastestMode(activity)?.refreshRate?.let { Math.round(it) } ?: 0 }.getOrDefault(0)

    /** Without a request Android keeps apps at 60 Hz even on a 120 Hz panel. */
    /** Keeps Wi-Fi out of power save while video is on screen (Moonlight does the same). */
    private fun holdWifi(activity: Activity, streaming: Boolean) {
        if (!streaming) {
            wifiLock?.let { lock -> runCatching { if (lock.isHeld) lock.release() } }
            return
        }
        val lock = wifiLock ?: runCatching {
            val wifi = activity.applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            @Suppress("DEPRECATION")
            val mode = if (Build.VERSION.SDK_INT >= 29) {
                WifiManager.WIFI_MODE_FULL_LOW_LATENCY
            } else {
                WifiManager.WIFI_MODE_FULL_HIGH_PERF
            }
            wifi.createWifiLock(mode, "Desklasso:stream").apply { setReferenceCounted(false) }
        }.getOrNull()?.also { wifiLock = it } ?: return
        runCatching { if (!lock.isHeld) lock.acquire() }
            .onFailure { android.util.Log.w("Desklasso", "Wi-Fi low-latency lock unavailable", it) }
    }

    private fun preferFastestMode(activity: Activity, streaming: Boolean) {
        holdWifi(activity, streaming)
        val window = activity.window ?: return
        // Screen-off locks the app out of the network (sendmsg EPERM), so stay awake while streaming.
        if (streaming) window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        else window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        val modeId = if (streaming) runCatching { fastestMode(activity)?.modeId }.getOrNull() ?: 0 else 0
        val attributes = window.attributes
        if (attributes.preferredDisplayModeId == modeId) return
        attributes.preferredDisplayModeId = modeId
        window.attributes = attributes
    }

    @JvmStatic
    fun layoutSurface(activity: Activity, web: WebView, x: Int, y: Int, width: Int, height: Int, visible: Boolean) {
        ui.post {
            if (visible && webView !== web) {
                try {
                    attach(activity, web)
                } catch (error: RuntimeException) {
                    android.util.Log.w("Desklasso", "Could not attach the native video surface", error)
                }
            }
            val target = view ?: return@post
            if (webView !== web) return@post
            val root = target.parent as? FrameLayout ?: return@post
            preferFastestMode(activity, visible)
            if (!visible) {
                target.layoutParams = FrameLayout.LayoutParams(1, 1)
                return@post
            }
            val webOrigin = IntArray(2)
            val rootOrigin = IntArray(2)
            web.getLocationInWindow(webOrigin)
            root.getLocationInWindow(rootOrigin)
            target.layoutParams = FrameLayout.LayoutParams(
                width.coerceAtLeast(1), height.coerceAtLeast(1), Gravity.TOP or Gravity.LEFT,
            ).apply {
                leftMargin = x + webOrigin[0] - rootOrigin[0]
                topMargin = y + webOrigin[1] - rootOrigin[1]
            }
        }
    }

    @JvmStatic
    @Synchronized
    fun resetSession() {
        restartDecoder()
        ui.post { view?.layoutParams = FrameLayout.LayoutParams(1, 1) }
    }

    // Mid-stream recovery: keep the video view's size, or the picture goes black.
    @JvmStatic
    @Synchronized
    fun restartDecoder() {
        release()
        failures = 0
    }

    @JvmStatic
    @Synchronized
    fun onNativeVideoFrame(bytes: ByteArray, timestampUs: Long, codec: Int, width: Int, height: Int, keyframe: Boolean) {
        if (surface == null || failures >= 3 || width !in 16..8192 || height !in 16..8192) return
        val stream = when (codec) {
            1 -> Format(MediaFormat.MIMETYPE_VIDEO_HEVC, width, height, MediaCodecInfo.CodecProfileLevel.HEVCProfileMain)
            2 -> Format(MediaFormat.MIMETYPE_VIDEO_AVC, width, height, 0)
            3 -> Format(MediaFormat.MIMETYPE_VIDEO_HEVC, width, height, MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10)
            5 -> Format(MediaFormat.MIMETYPE_VIDEO_AV1, width, height, 0)
            else -> return
        }
        if (keyframe) {
            // An IDR needs nothing older: drop the backlog for latency, unless it only waits its turn.
            val last = queued.lastOrNull()
            if (last == null || Playout.earlyNs(last.pts, System.nanoTime()) == 0L) queued.clear()
            waitingForKeyframe = false
        } else {
            if (waitingForKeyframe || stream != (queued.lastOrNull()?.format ?: format)) return
            if (queued.size >= MAX_QUEUED ||
                (queued.size >= WEDGED_QUEUE && System.nanoTime() - lastInputNs > WEDGED_NS)
            ) {
                // MediaCodec stopped taking input (MTK HEVC can wedge mid-stream): a fresh
                // codec on the next IDR recovers in ~150 ms instead of waiting for the watchdog.
                release()
                nativeNotifyDecoderReset()
                return
            }
        }
        // The codec had nothing to take during a network stall: start the wedge clock now.
        if (queued.isEmpty()) lastInputNs = System.nanoTime()
        queued.addLast(AccessUnit(bytes, timestampUs, stream, keyframe, System.nanoTime()))
        if (!inputPosted) inputPosted = outputHandler.post(submitPending)
    }

    private fun submit() {
        val target = surface ?: return
        while (true) {
            val frame = queued.firstOrNull() ?: return
            if (frame.format != format) {
                if (!frame.keyframe) {
                    queued.removeFirst()
                    continue
                }
                val backlog = queued.toList()
                release()
                queued.addAll(backlog)
                waitingForKeyframe = false
                start(frame.format, target)
            }
            val active = decoder ?: return
            val now = System.nanoTime()
            val early = Playout.earlyNs(frame.pts, now)
            if (early > 1_000_000L) {
                // The decoder isn't stuck, it is not asked yet.
                lastInputNs = now
                outputHandler.removeCallbacks(submitPending)
                inputPosted = false
                outputHandler.postDelayed(submitPending, early / 1_000_000L)
                return
            }
            val index = inputs.removeFirstOrNull() ?: return
            queued.removeFirst()
            lastInputNs = now
            // Only up to when it was wanted: a wait for the decoder after that is real lateness.
            if (heldBack.size >= 32) heldBack.remove(heldBack.keys.first())
            heldBack[frame.pts] = Playout.earlyNs(frame.pts, frame.arrived).coerceAtMost(now - frame.arrived)
            val input = checkNotNull(active.getInputBuffer(index))
            input.clear()
            input.put(frame.bytes)
            remember(submitted, frame.pts)
            active.queueInputBuffer(
                index, 0, frame.bytes.size, frame.pts,
                if (frame.keyframe) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0,
            )
        }
    }

    private fun start(stream: Format, target: Surface) {
        fun baseFormat() = MediaFormat.createVideoFormat(stream.mime, stream.width, stream.height).apply {
            if (stream.profile != 0) setInteger(MediaFormat.KEY_PROFILE, stream.profile)
            setInteger(MediaFormat.KEY_PRIORITY, 0)
            if (Build.VERSION.SDK_INT >= 30) setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
        }
        val settings = baseFormat()
        val codec = hardwareDecoders.firstOrNull { info ->
            info.supportedTypes.any { it.equals(stream.mime, ignoreCase = true) } &&
                info.getCapabilitiesForType(stream.mime).isFormatSupported(settings)
        } ?: throw IllegalStateException("Hardware decoder unavailable")
        settings.setFloat(MediaFormat.KEY_OPERATING_RATE, Short.MAX_VALUE.toFloat())
        fun configure(format: MediaFormat): MediaCodec {
            val active = MediaCodec.createByCodecName(codec.name)
            decoder = active
            active.setCallback(object : MediaCodec.Callback() {
                override fun onInputBufferAvailable(source: MediaCodec, index: Int) {
                    synchronized(this@VmaxLowLatencyDecoder) {
                        if (source !== decoder) return
                        inputs.addLast(index)
                        try {
                            submit()
                        } catch (error: RuntimeException) {
                            recover(error)
                        }
                    }
                }

                override fun onOutputBufferAvailable(source: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
                    synchronized(this@VmaxLowLatencyDecoder) {
                        if (source !== decoder) return
                        try {
                            if ((info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0) {
                                source.releaseOutputBuffer(index, false)
                                return
                            }
                            val pts = info.presentationTimeUs
                            val now = System.nanoTime()
                            nativeReportDecoded(elapsedUs(submitted.remove(pts), now))
                            Playout.observe(now - (heldBack.remove(pts) ?: 0L), pts)
                            present(source, index, pts, now)
                        } catch (error: RuntimeException) {
                            recover(error)
                        }
                    }
                }

                override fun onOutputFormatChanged(source: MediaCodec, format: MediaFormat) = Unit

                override fun onError(source: MediaCodec, error: MediaCodec.CodecException) {
                    synchronized(this@VmaxLowLatencyDecoder) {
                        if (source === decoder) recover(error)
                    }
                }
            }, outputHandler)
            active.configure(format, target, null, 0)
            return active
        }
        val active = try {
            configure(settings)
        } catch (error: RuntimeException) {
            // Some vendor codecs reject the operating-rate hint.
            val backlog = queued.toList()
            release()
            queued.addAll(backlog)
            waitingForKeyframe = false
            configure(baseFormat())
        }
        active.setOnFrameRenderedListener({ source, pts, renderTime ->
            synchronized(this) {
                if (source === decoder) {
                    nativeNotifyFrameRendered(elapsedUs(released.remove(pts), renderTime))
                }
            }
        }, outputHandler)
        active.start()
        lastInputNs = System.nanoTime()
        format = stream
        nativeReportVideoSize(stream.width, stream.height)
    }

    /**
     * Gives SurfaceFlinger the frame with the render time it should be shown at: its playout
     * time, but never in the same refresh as the frame before (see [Cadence]).
     */
    private fun present(source: MediaCodec, index: Int, pts: Long, now: Long) {
        while (scheduled.isNotEmpty() && scheduled.first() <= now) scheduled.removeFirst()
        // SurfaceFlinger keeps release order, so a held frame that can go now goes first.
        val held = output
        if (held != null && (held.at - now <= SCHEDULE_MIN_NS || scheduled.size < MAX_SCHEDULED)) {
            outputHandler.removeCallbacks(renderPending)
            releaseHeld(source, now)
        }
        val refresh = refresh(now)
        // A clock jump or a new stream: show it now rather than hold a picture for long.
        val due = Playout.dueNs(pts)?.takeIf { it - now <= Playout.SMOOTHEST_NS + SCHEDULE_MIN_NS } ?: now
        var at = maxOf(due, now)
        // A stream faster than the screen has to lose frames; SurfaceFlinger picks the newest.
        val next = if (Playout.intervalNs() * 10 < refresh * 9) 0L else lastAt + refresh
        if (at < next - SCHEDULE_MIN_NS) {
            // Still queued ahead, so this frame can take its refresh in place of it.
            val replace = lastAt > now + SCHEDULE_MIN_NS &&
                Cadence.dropLate(next - due, Playout.intervalNs(), true)
            at = if (replace) lastAt else next
        } else {
            Cadence.dropLate(0, Playout.intervalNs(), false)
        }
        if (at - now > SCHEDULE_MIN_NS && scheduled.size < MAX_SCHEDULED) {
            remember(released, pts)
            source.releaseOutputBuffer(index, at)
            scheduled.addLast(at)
            lastAt = at
            return
        }
        // Due now, or the codec's spare output buffers are all queued: hold it until a
        // refresh frees one. A newer frame arriving first takes the held one's place.
        val previous = output
        if (previous != null) {
            source.releaseOutputBuffer(previous.index, false)
            if (previous.at > 0) at = minOf(at, maxOf(previous.at, now))
        }
        val wait = if (at - now > SCHEDULE_MIN_NS) maxOf(scheduled.first() - now, 0L) else 0L
        output = Output(index, pts, if (at - now > SCHEDULE_MIN_NS) at else 0L)
        lastAt = maxOf(at, now)
        outputHandler.removeCallbacks(renderPending)
        outputHandler.postDelayed(renderPending, wait / 1_000_000L)
    }

    private fun releaseHeld(active: MediaCodec, now: Long) {
        val frame = output ?: return
        output = null
        while (scheduled.isNotEmpty() && scheduled.first() <= now) scheduled.removeFirst()
        remember(released, frame.pts)
        val at = maxOf(now, frame.at)
        // A current timestamp lets SurfaceFlinger drop this frame for a newer one;
        // without it a burst after a stall queues up and stays on as delay.
        active.releaseOutputBuffer(frame.index, at)
        if (at - now > SCHEDULE_MIN_NS) scheduled.addLast(at)
    }

    /** The screen's current refresh period, read at most once a second. */
    private fun refresh(now: Long): Long {
        if (now - refreshCheckedNs > 1_000_000_000L) {
            refreshCheckedNs = now
            val hz = view?.display?.refreshRate ?: 0f
            if (hz in 20f..500f) refreshNs = (1_000_000_000.0 / hz).toLong()
        }
        return refreshNs
    }

    private fun decoderCapabilities(): Int {
        var codecs = 0
        for (info in hardwareDecoders) {
            for (mime in info.supportedTypes) {
                when (mime.lowercase()) {
                    MediaFormat.MIMETYPE_VIDEO_AVC -> codecs = codecs or (1 shl 2)
                    MediaFormat.MIMETYPE_VIDEO_AV1 -> codecs = codecs or (1 shl 5)
                    MediaFormat.MIMETYPE_VIDEO_HEVC -> {
                        codecs = codecs or (1 shl 1)
                        val profiles = info.getCapabilitiesForType(mime).profileLevels
                        if (profiles.any { it.profile == MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10 }) {
                            codecs = codecs or (1 shl 3)
                        }
                    }
                }
            }
        }
        return codecs
    }

    private fun remember(timestamps: LinkedHashMap<Long, Long>, pts: Long) {
        if (timestamps.size >= 32) timestamps.remove(timestamps.keys.first())
        timestamps[pts] = System.nanoTime()
    }

    private fun elapsedUs(start: Long?, end: Long): Int {
        return if (start == null) 0 else ((end - start) / 1_000L).coerceIn(0, 250_000).toInt()
    }

    private fun recover(error: RuntimeException) {
        android.util.Log.w("Desklasso", "MediaCodec stream failed", error)
        failures++
        release()
        nativeNotifyDecoderReset()
    }

    private fun release() {
        val active = decoder
        decoder = null
        format = null
        waitingForKeyframe = true
        queued.clear()
        inputs.clear()
        output = null
        inputPosted = false
        outputHandler.removeCallbacks(submitPending)
        outputHandler.removeCallbacks(renderPending)
        submitted.clear()
        heldBack.clear()
        released.clear()
        scheduled.clear()
        lastAt = 0L
        Playout.reset()
        Cadence.reset()
        try {
            active?.release()
        } catch (error: IllegalStateException) {
            android.util.Log.w("Desklasso", "MediaCodec release failed", error)
        }
    }
}

package com.vmax.app

import android.os.Build
import android.view.InputDevice
import android.view.MotionEvent
import android.view.View
import android.webkit.WebView
import kotlin.math.roundToInt

/**
 * A USB or Bluetooth mouse on the phone, captured for the stream the way a PC game
 * captures it. Android's pointer capture hands over the mouse's own relative counts,
 * without the phone's pointer speed or acceleration, and they go straight to Rust
 * without passing through the page. Main thread only.
 */
object VmaxPointer {
    private var view: WebView? = null
    private var buttons = 0
    private var restX = 0f
    private var restY = 0f

    @JvmStatic private external fun nativeMove(dx: Int, dy: Int)
    @JvmStatic private external fun nativeButton(button: Int, pressed: Boolean)
    @JvmStatic private external fun nativeWheel(dx: Int, dy: Int)

    /** Captures or releases the mouse. Pointer capture needs Android 8. */
    @JvmStatic
    fun setCapture(webView: WebView, active: Boolean) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
            report(webView, false)
            return
        }
        if (active) {
            view = webView
            webView.setOnCapturedPointerListener { _, event -> captured(event) }
            // The capture ends by itself when the app loses focus; the page has to know.
            webView.viewTreeObserver.addOnWindowFocusChangeListener(focusListener)
            webView.requestFocus()
            webView.requestPointerCapture()
            // Android reports the new state on the next frame.
            webView.post { report(webView, webView.hasPointerCapture()) }
        } else {
            release(webView)
        }
    }

    private val focusListener = android.view.ViewTreeObserver.OnWindowFocusChangeListener { focused ->
        if (!focused) view?.let(::release)
    }

    private fun release(webView: WebView) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        webView.viewTreeObserver.removeOnWindowFocusChangeListener(focusListener)
        if (webView.hasPointerCapture()) webView.releasePointerCapture()
        webView.setOnCapturedPointerListener(null)
        releaseButtons()
        restX = 0f
        restY = 0f
        if (view === webView) view = null
        report(webView, false)
    }

    private fun report(webView: View, captured: Boolean) {
        (webView as? WebView)?.evaluateJavascript(
            "window.dispatchEvent(new CustomEvent('vmax-mouse-capture',{detail:$captured}))",
            null,
        )
    }

    private fun captured(event: MotionEvent): Boolean {
        // A touchpad in capture reports finger positions, not mouse counts; leave it.
        if (event.source and InputDevice.SOURCE_MOUSE_RELATIVE != InputDevice.SOURCE_MOUSE_RELATIVE) return false
        when (event.actionMasked) {
            MotionEvent.ACTION_SCROLL -> {
                // One notch is 120, as on Windows; Android counts up as positive.
                val dy = (-event.getAxisValue(MotionEvent.AXIS_VSCROLL) * 120f).roundToInt()
                val dx = (event.getAxisValue(MotionEvent.AXIS_HSCROLL) * 120f).roundToInt()
                if (dx != 0 || dy != 0) runCatching { nativeWheel(dx, dy) }
            }
            else -> {
                // Several counts can arrive in one event; every one of them counts.
                var x = restX
                var y = restY
                for (i in 0 until event.historySize) {
                    x += event.getHistoricalX(i)
                    y += event.getHistoricalY(i)
                }
                x += event.x
                y += event.y
                val dx = x.toInt()
                val dy = y.toInt()
                restX = x - dx
                restY = y - dy
                if (dx != 0 || dy != 0) runCatching { nativeMove(dx, dy) }
            }
        }
        sendButtons(event.buttonState)
        return true
    }

    // Android button bits, in the browser's numbering: left, middle, right, back, forward.
    private val map = intArrayOf(
        MotionEvent.BUTTON_PRIMARY, 0,
        MotionEvent.BUTTON_TERTIARY, 1,
        MotionEvent.BUTTON_SECONDARY, 2,
        MotionEvent.BUTTON_BACK, 3,
        MotionEvent.BUTTON_FORWARD, 4,
    )

    private fun sendButtons(state: Int) {
        val changed = state xor buttons
        if (changed == 0) return
        for (i in map.indices step 2) {
            val bit = map[i]
            if (changed and bit != 0) runCatching { nativeButton(map[i + 1], state and bit != 0) }
        }
        buttons = state
    }

    private fun releaseButtons() = sendButtons(0)
}

package com.vmax.app

import android.app.Activity
import android.content.pm.ActivityInfo
import android.os.Build
import android.view.View
import android.view.ViewTreeObserver
import android.view.WindowManager
import android.webkit.WebView
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat

/** Full screen, landscape and the on-screen keyboard while a stream plays. Main thread only. */
object VmaxScreen {
    private var restoreBars: ViewTreeObserver.OnWindowFocusChangeListener? = null

    @JvmStatic
    fun setStreaming(activity: Activity, webView: WebView, active: Boolean) {
        VmaxGamepad.setStreaming(activity, active)
        VmaxPhone.setStreaming(activity, webView, active)
        val window = activity.window ?: return
        val controller = WindowCompat.getInsetsController(window, webView)
        val observer = window.decorView.viewTreeObserver
        restoreBars?.let(observer::removeOnWindowFocusChangeListener)
        restoreBars = null
        val content = activity.findViewById<View>(android.R.id.content)
        ViewCompat.setOnApplyWindowInsetsListener(content, null)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode = when {
                    !active -> WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_DEFAULT
                    else -> WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
                }
            }
        }
        if (active) {
            activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
            controller.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            controller.hide(WindowInsetsCompat.Type.systemBars())
            // Older Android versions bring the bars back after a dialog, another app or the keyboard.
            restoreBars = ViewTreeObserver.OnWindowFocusChangeListener { focused ->
                if (focused) controller.hide(WindowInsetsCompat.Type.systemBars())
            }.also(observer::addOnWindowFocusChangeListener)
            // Android's own hide key leaves the page's text field focused; the page has to know.
            var keyboardShown = false
            ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
                val shown = insets.isVisible(WindowInsetsCompat.Type.ime())
                if (keyboardShown && !shown) webView.evaluateJavascript("document.activeElement?.blur()", null)
                keyboardShown = shown
                ViewCompat.onApplyWindowInsets(view, insets)
            }
        } else {
            activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
            controller.show(WindowInsetsCompat.Type.systemBars())
        }
    }

    /** Turns the phone's picture upright, or back on its side. */
    @JvmStatic
    fun setUpright(activity: Activity, webView: WebView, active: Boolean) {
        activity.requestedOrientation = if (active) ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
            else ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
    }

    /** Puts the stream in a small window over other apps. */
    @JvmStatic
    fun setSmallWindow(activity: Activity, webView: WebView, active: Boolean) {
        if (active) VmaxPhone.enterSmallWindow(activity)
    }

    /** Captures a USB or Bluetooth mouse for the stream, or releases it. */
    @JvmStatic
    fun setMouseCapture(activity: Activity, webView: WebView, active: Boolean) {
        VmaxPointer.setCapture(webView, active)
    }

    /** The page has focused its text field; a WebView does not always open the keyboard for that. */
    @JvmStatic
    fun setKeyboard(activity: Activity, webView: WebView, visible: Boolean) {
        val window = activity.window ?: return
        val controller = WindowCompat.getInsetsController(window, webView)
        if (visible) {
            webView.requestFocus()
            controller.show(WindowInsetsCompat.Type.ime())
        } else {
            controller.hide(WindowInsetsCompat.Type.ime())
            if (restoreBars != null) controller.hide(WindowInsetsCompat.Type.systemBars())
        }
    }
}

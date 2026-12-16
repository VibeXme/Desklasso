package com.vmax.app

import android.app.Activity
import android.content.Context
import android.hardware.input.InputManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.Window
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.roundToInt

/**
 * A controller plugged into or paired with the phone, sent to the host while a stream plays.
 * Android hands controller buttons and sticks to the activity's window; the generated
 * MainActivity does nothing with them, so this wraps the window's callback instead.
 * Main thread only, apart from [playRumble].
 */
object VmaxGamepad {
    // XInput button bits, the same ones the Windows and Linux viewers send.
    private const val DPAD_UP = 0x0001
    private const val DPAD_DOWN = 0x0002
    private const val DPAD_LEFT = 0x0004
    private const val DPAD_RIGHT = 0x0008
    private const val START = 0x0010
    private const val BACK = 0x0020
    private const val LEFT_THUMB = 0x0040
    private const val RIGHT_THUMB = 0x0080
    private const val LEFT_SHOULDER = 0x0100
    private const val RIGHT_SHOULDER = 0x0200
    private const val GUIDE = 0x0400
    private const val A = 0x1000
    private const val B = 0x2000
    private const val X = 0x4000
    private const val Y = 0x8000

    private var original: Window.Callback? = null
    private var wrapped: Window? = null
    private var deviceListener: InputManager.InputDeviceListener? = null
    private var activeDevice = -1

    private var buttons = 0
    private var hatButtons = 0
    private var digitalLeft = false
    private var digitalRight = false
    private var leftTrigger = 0
    private var rightTrigger = 0
    private var leftX = 0
    private var leftY = 0
    private var rightX = 0
    private var rightY = 0

    @Volatile private var vibrator: Vibrator? = null
    @Volatile private var phoneVibrator: Vibrator? = null

    @JvmStatic private external fun nativeControllerState(
        buttons: Int, lt: Int, rt: Int, lx: Int, ly: Int, rx: Int, ry: Int,
    )
    @JvmStatic private external fun nativeAttach()

    /** Starts or stops reading controllers. Called with VmaxScreen.setStreaming. */
    @JvmStatic
    fun setStreaming(activity: Activity, active: Boolean) {
        val window = activity.window ?: return
        if (active) {
            runCatching { nativeAttach() }
            phoneVibrator = systemVibrator(activity)
            if (wrapped !== window) {
                detach()
                val inner = window.callback ?: return
                original = inner
                wrapped = window
                window.callback = Callback(inner)
            }
            if (deviceListener == null) {
                val input = activity.getSystemService(Context.INPUT_SERVICE) as InputManager
                val listener = object : InputManager.InputDeviceListener {
                    override fun onInputDeviceAdded(deviceId: Int) {}
                    override fun onInputDeviceChanged(deviceId: Int) {}
                    override fun onInputDeviceRemoved(deviceId: Int) {
                        if (deviceId == activeDevice) reset()
                    }
                }
                input.registerInputDeviceListener(listener, Handler(Looper.getMainLooper()))
                deviceListener = listener
            }
        } else {
            detach()
            deviceListener?.let {
                (activity.getSystemService(Context.INPUT_SERVICE) as InputManager).unregisterInputDeviceListener(it)
            }
            deviceListener = null
            reset()
        }
    }

    private fun detach() {
        val window = wrapped
        val inner = original
        if (window != null && inner != null && window.callback is Callback) window.callback = inner
        wrapped = null
        original = null
    }

    private fun reset() {
        buttons = 0; hatButtons = 0; digitalLeft = false; digitalRight = false
        leftTrigger = 0; rightTrigger = 0; leftX = 0; leftY = 0; rightX = 0; rightY = 0
        activeDevice = -1
        vibrator?.cancel()
        vibrator = null
        runCatching { nativeControllerState(-1, 0, 0, 0, 0, 0, 0) }
    }

    private fun isController(source: Int) =
        source and InputDevice.SOURCE_GAMEPAD == InputDevice.SOURCE_GAMEPAD ||
            source and InputDevice.SOURCE_JOYSTICK == InputDevice.SOURCE_JOYSTICK

    private fun bit(keyCode: Int) = when (keyCode) {
        KeyEvent.KEYCODE_BUTTON_A -> A
        KeyEvent.KEYCODE_BUTTON_B -> B
        KeyEvent.KEYCODE_BUTTON_X -> X
        KeyEvent.KEYCODE_BUTTON_Y -> Y
        KeyEvent.KEYCODE_BUTTON_L1 -> LEFT_SHOULDER
        KeyEvent.KEYCODE_BUTTON_R1 -> RIGHT_SHOULDER
        KeyEvent.KEYCODE_BUTTON_THUMBL -> LEFT_THUMB
        KeyEvent.KEYCODE_BUTTON_THUMBR -> RIGHT_THUMB
        KeyEvent.KEYCODE_BUTTON_START -> START
        KeyEvent.KEYCODE_BUTTON_SELECT -> BACK
        KeyEvent.KEYCODE_BUTTON_MODE -> GUIDE
        KeyEvent.KEYCODE_DPAD_UP -> DPAD_UP
        KeyEvent.KEYCODE_DPAD_DOWN -> DPAD_DOWN
        KeyEvent.KEYCODE_DPAD_LEFT -> DPAD_LEFT
        KeyEvent.KEYCODE_DPAD_RIGHT -> DPAD_RIGHT
        else -> 0
    }

    private fun key(event: KeyEvent): Boolean {
        if (!isController(event.source)) return false
        val down = event.action == KeyEvent.ACTION_DOWN
        when (event.keyCode) {
            // Triggers that only report a click.
            KeyEvent.KEYCODE_BUTTON_L2 -> digitalLeft = down
            KeyEvent.KEYCODE_BUTTON_R2 -> digitalRight = down
            // Some controllers send Back for their select or B button.
            KeyEvent.KEYCODE_BACK -> buttons = if (down) buttons or BACK else buttons and BACK.inv()
            else -> {
                val bit = bit(event.keyCode)
                if (bit == 0) return false
                buttons = if (down) buttons or bit else buttons and bit.inv()
            }
        }
        use(event.deviceId)
        send()
        return true
    }

    private fun motion(event: MotionEvent): Boolean {
        if (!isController(event.source) || event.action != MotionEvent.ACTION_MOVE) return false
        val device = event.device
        fun axis(code: Int): Float {
            val value = event.getAxisValue(code)
            val flat = device?.getMotionRange(code, event.source)?.flat ?: 0f
            return if (abs(value) <= max(flat, 0.05f)) 0f else value.coerceIn(-1f, 1f)
        }
        fun stick(value: Float) = (value * if (value < 0) 32768f else 32767f).roundToInt().coerceIn(-32768, 32767)
        fun trigger(vararg codes: Int) = (codes.maxOf { axis(it) }.coerceIn(0f, 1f) * 255f).roundToInt()
        leftX = stick(axis(MotionEvent.AXIS_X))
        // Android counts down as positive; XInput counts up.
        leftY = stick(-axis(MotionEvent.AXIS_Y))
        rightX = stick(axis(MotionEvent.AXIS_Z))
        rightY = stick(-axis(MotionEvent.AXIS_RZ))
        leftTrigger = trigger(MotionEvent.AXIS_LTRIGGER, MotionEvent.AXIS_BRAKE)
        rightTrigger = trigger(MotionEvent.AXIS_RTRIGGER, MotionEvent.AXIS_GAS)
        val hatX = event.getAxisValue(MotionEvent.AXIS_HAT_X)
        val hatY = event.getAxisValue(MotionEvent.AXIS_HAT_Y)
        hatButtons = (if (hatX < -0.5f) DPAD_LEFT else 0) or (if (hatX > 0.5f) DPAD_RIGHT else 0) or
            (if (hatY < -0.5f) DPAD_UP else 0) or (if (hatY > 0.5f) DPAD_DOWN else 0)
        use(event.deviceId)
        send()
        return true
    }

    private fun use(deviceId: Int) {
        if (deviceId == activeDevice) return
        activeDevice = deviceId
        vibrator = InputDevice.getDevice(deviceId)?.let { device ->
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) device.vibratorManager.defaultVibrator
            else @Suppress("DEPRECATION") device.vibrator
        }?.takeIf { it.hasVibrator() }
    }

    private fun send() {
        // A pad reports its d-pad as keys or as a hat; either one presses it.
        val pressed = buttons or hatButtons
        val lt = if (digitalLeft) 255 else leftTrigger
        val rt = if (digitalRight) 255 else rightTrigger
        runCatching { nativeControllerState(pressed, lt, rt, leftX, leftY, rightX, rightY) }
    }

    /** Host rumble: the controller's motors, or the phone itself for the on-screen controller. */
    @JvmStatic
    fun playRumble(large: Int, small: Int, durationMs: Int, touch: Boolean) {
        val target = (if (touch) phoneVibrator else vibrator) ?: return
        val strength = max(large, small).coerceIn(0, 255)
        if (strength == 0) {
            target.cancel()
            return
        }
        val amplitude = if (target.hasAmplitudeControl()) strength.coerceAtLeast(1) else VibrationEffect.DEFAULT_AMPLITUDE
        runCatching { target.vibrate(VibrationEffect.createOneShot(durationMs.toLong().coerceAtLeast(1), amplitude)) }
    }

    private fun systemVibrator(activity: Activity): Vibrator? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            (activity.getSystemService(Context.VIBRATOR_MANAGER_SERVICE) as? VibratorManager)?.defaultVibrator
        } else {
            @Suppress("DEPRECATION") activity.getSystemService(Context.VIBRATOR_SERVICE) as? Vibrator
        }?.takeIf { it.hasVibrator() }

    private class Callback(private val inner: Window.Callback) : Window.Callback by inner {
        override fun dispatchKeyEvent(event: KeyEvent): Boolean = key(event) || inner.dispatchKeyEvent(event)
        override fun dispatchGenericMotionEvent(event: MotionEvent): Boolean =
            motion(event) || inner.dispatchGenericMotionEvent(event)
    }
}

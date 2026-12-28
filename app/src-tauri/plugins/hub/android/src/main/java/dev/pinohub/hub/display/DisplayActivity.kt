package dev.pinohub.hub.display

import android.app.Activity
import android.app.KeyguardManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.os.Bundle
import android.os.PowerManager
import android.view.Display
import android.view.Gravity
import android.view.InputDevice
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.WindowManager
import android.view.animation.Animation
import android.view.animation.LinearInterpolator
import android.view.animation.RotateAnimation
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import android.window.OnBackInvokedDispatcher
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.R
import dev.pinohub.hub.tunnel.TunnelService
import dev.pinohub.hub.tunnel.TunnelSettings
import dev.threepino.updaterestart.UpdateRestart
import dev.threepino.updaterestart.WorkKind
import java.io.DataInputStream
import java.net.InetAddress
import java.net.Socket
import java.net.SocketTimeoutException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

/**
 * The PC's extra screen (development/display.md). The PC starts it with `adb shell am start -n
 * dev.pinohub.app/dev.pinohub.hub.display.DisplayActivity --ei port <port>` and listens on that port; `adb reverse`
 * makes it reachable here. The screen shows the PC's picture and sends the touches back.
 *
 * The way up it is held in is the user's setting ([DisplayOrientation], read when the screen opens). The PC is told
 * how it is held at the start and whenever it turns; the PC makes its monitor that shape and sends the picture again.
 *
 * Another app in front does not end the use: the picture stops (the PC takes and sends none, the decoder is let go)
 * and comes again when this screen is shown. Back, the screen's lock and the PC's end still end it, and the PC takes
 * the extra screen away with it. With a PC that cannot keep a hidden screen, leaving ends it too.
 *
 * A PC that measures its delay (a beta, once) asks this screen for the times of the pictures and the touches, and to
 * try ways that could be faster; nothing of it is done otherwise.
 */
class DisplayActivity : Activity(), SurfaceHolder.Callback {
    private lateinit var root: FrameLayout
    private lateinit var surfaceView: SurfaceView
    private lateinit var spinner: ImageView
    private var port = 0
    private var session: Session? = null
    /** The session as work that an update of pinohub interrupts. */
    private var work: AutoCloseable? = null
    /** The note that the device's setting cuts the pen ([PenSetting]), and whether the user closed it. */
    private var penNote: View? = null
    private var penNoteClosed = false

    /** The size of the picture the PC sends (0: none yet); set by the reader, used by the screen's thread. */
    @Volatile private var pictureWidth = 0
    @Volatile private var pictureHeight = 0

    /** The screen's lock ends the use of a hidden screen too (a shown one hears of it in onStop). */
    private val screenOff = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (session?.hidden == true) leave("the screen went off")
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        registerReceiver(screenOff, IntentFilter(Intent.ACTION_SCREEN_OFF))
        requestedOrientation = DisplayOrientation.requested(TunnelSettings(this).displayOrientation)
        // The screen is open: the question whether it should be is answered
        DisplayOffer.cancel(this)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        if (Build.VERSION.SDK_INT >= 27) {
            setShowWhenLocked(true)
            setTurnScreenOn(true)
        }
        root = FrameLayout(this).apply { setBackgroundColor(Color.BLACK) }
        // The screen turned: the picture it has keeps its shape in the new size until the PC's own arrives
        // What the screen is shows how it is held, whether or not Android said so in a configuration change
        root.addOnLayoutChangeListener { _, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom ->
            if (right - left != oldRight - oldLeft || bottom - top != oldBottom - oldTop) {
                applyFit()
                if (right > left && bottom > top) session?.turned(right - left > bottom - top)
            }
        }
        // Back ends the use. Since Android 13 the gesture goes to a callback (onBackPressed is not called then)
        if (Build.VERSION.SDK_INT >= 33) {
            onBackInvokedDispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT) { leave("back") }
        }
        surfaceView = SurfaceView(this)
        surfaceView.holder.addCallback(this)
        surfaceView.setOnTouchListener { view, event -> sendTouch(view, event) }
        surfaceView.setOnHoverListener { view, event -> sendHover(view, event) }
        root.addView(surfaceView, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT, Gravity.CENTER))
        // Over the picture, which has not come yet: a black screen says nothing
        spinner = ImageView(this).apply { setImageResource(R.drawable.pinohub_ic_loader) }
        root.addView(spinner, FrameLayout.LayoutParams(FrameLayout.LayoutParams.WRAP_CONTENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.CENTER))
        spin(true)
        setContentView(root)
        hideBars()
        port = intent.getIntExtra(EXTRA_PORT, 0)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        // The PC started again: the old session is over
        val next = intent.getIntExtra(EXTRA_PORT, 0)
        if (next != port) {
            port = next
            end("the PC started again")
            if (surfaceView.holder.surface.isValid) begin(surfaceView.holder)
        }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        session?.turned(newConfig.orientation == Configuration.ORIENTATION_LANDSCAPE)
    }

    /** Whether the screen is wider than it is tall: what is laid out, or what Android says before the first layout. */
    private fun landscape(): Boolean =
        if (root.width > 0 && root.height > 0) {
            root.width > root.height
        } else {
            resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
        }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) {
            hideBars()
            notePen()
        }
    }

    /** The names of this device's pens. */
    private fun penDevices(): List<String> = InputDevice.getDeviceIds().toList()
        .mapNotNull { InputDevice.getDevice(it) }
        .filter { it.supportsSource(InputDevice.SOURCE_STYLUS) }
        .map { it.name }

    /**
     * Shows the note while the device's setting cuts the pen here, over the picture, which goes on all the same. It is
     * looked at again when this screen is in front again (the setting may be changed by then).
     */
    private fun notePen() {
        val off = !penNoteClosed && PenSetting.read(this)?.penOff == true && penDevices().isNotEmpty()
        val shown = penNote
        if (!off) {
            if (shown != null) root.removeView(shown)
            penNote = null
            return
        }
        if (shown != null) return
        AppLog.i(TAG, "noted: the device's high refresh rate setting cuts the pen", change = true)
        val note = penNoteView()
        penNote = note
        val margin = dp(24)
        root.addView(
            note,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.WRAP_CONTENT, FrameLayout.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL,
            ).apply { setMargins(margin, margin, margin, margin) },
        )
    }

    private fun penNoteView(): View {
        fun text(label: Int, color: Int) = TextView(this).apply {
            setText(label)
            setTextColor(color)
            textSize = 16f
            setPadding(dp(16), dp(12), dp(16), dp(12))
        }
        fun button(label: Int, pressed: () -> Unit) = text(label, Color.rgb(138, 180, 248)).apply {
            isClickable = true
            setOnClickListener { pressed() }
        }
        val buttons = LinearLayout(this).apply {
            gravity = Gravity.END
            addView(button(R.string.pinohub_display_pen_close) {
                penNoteClosed = true
                notePen()
            })
            addView(button(R.string.pinohub_display_pen_settings) { PenSetting.open(this@DisplayActivity) })
        }
        return LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = GradientDrawable().apply {
                setColor(Color.rgb(48, 49, 52))
                cornerRadius = dp(12).toFloat()
            }
            setPadding(dp(8), dp(8), dp(8), dp(4))
            // A touch beside the buttons stays here: it is not one on the PC's screen
            isClickable = true
            addView(text(R.string.pinohub_display_pen_off, Color.WHITE))
            addView(buttons, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        }
    }

    private fun dp(value: Int): Int = Math.round(value * resources.displayMetrics.density)

    override fun surfaceCreated(holder: SurfaceHolder) {
        val active = session
        if (active == null) begin(holder) else show(active)
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {}

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        val active = session ?: return
        if (active.keeps && !isFinishing) {
            active.hide()
        } else {
            end("the picture's surface went away (${if (screenOn()) "the screen is on" else "the screen went off"})")
        }
    }

    private fun show(active: Session) {
        // The spinner until the first picture: the last one is gone with the surface
        spin(true)
        active.show()
    }

    private fun locked(): Boolean = getSystemService(KeyguardManager::class.java)?.isKeyguardLocked ?: false

    private fun screenOn(): Boolean = getSystemService(PowerManager::class.java)?.isInteractive ?: true

    override fun onStop() {
        super.onStop()
        val active = session
        if (!isFinishing && active != null && active.keeps && screenOn() && !locked()) {
            active.hide()
        } else {
            leave(if (screenOn()) "another screen came in front" else "the screen went off")
        }
    }

    override fun onResume() {
        super.onResume()
        // In case the surface stayed while the screen was stopped (surfaceCreated does not come then)
        val active = session
        if (active != null && active.hidden && surfaceView.holder.surface.isValid) show(active)
        notePen()
    }

    /** Back on an Android before 13 (later ones use the callback of onCreate). */
    @Suppress("OVERRIDE_DEPRECATION")
    override fun onBackPressed() {
        leave("back")
    }

    /** Ends the use and the task with it: the PC takes the extra screen away, and nothing of this screen stays behind. */
    private fun leave(why: String) {
        if (!isFinishing) AppLog.i(TAG, "leaving: $why", change = true)
        end(why)
        if (!isFinishing) finishAndRemoveTask()
    }

    override fun onDestroy() {
        end("the screen was closed")
        unregisterReceiver(screenOff)
        super.onDestroy()
    }

    private fun begin(holder: SurfaceHolder) {
        if (session != null || port <= 0) return
        session = Session(port, holder, this).also { it.start() }
        // An update ends the use first, as the user's back does
        work = UpdateRestart.begin(WorkKind.DISPLAY) { leaveForUpdate() }
    }

    /** [leave] from the thread of an update, which waits until it is done. */
    private fun leaveForUpdate() {
        val left = CountDownLatch(1)
        runOnUiThread {
            leave("Pinohub is updated")
            left.countDown()
        }
        left.await(5, TimeUnit.SECONDS)
    }

    /** Ends the session; [why] goes to the log with it. */
    private fun end(why: String) {
        // Forget the session before closing it: its end must not finish this screen again
        val old = session
        session = null
        old?.close(why)
        work?.close()
        work = null
    }

    /** The spinner turns while the picture has not come (the first one, and the first of a new size). */
    private fun spin(on: Boolean) {
        if (!on) {
            spinner.clearAnimation()
            spinner.visibility = View.GONE
            return
        }
        if (spinner.visibility == View.VISIBLE && spinner.animation != null) return
        spinner.visibility = View.VISIBLE
        val turn = RotateAnimation(0f, 360f, Animation.RELATIVE_TO_SELF, 0.5f, Animation.RELATIVE_TO_SELF, 0.5f)
        turn.duration = 900
        turn.repeatCount = Animation.INFINITE
        turn.interpolator = LinearInterpolator()
        spinner.startAnimation(turn)
    }

    private fun waitForPicture(waiting: Boolean) {
        runOnUiThread { spin(waiting) }
    }

    /** The picture keeps its shape: the view is as large as it can be inside the screen with the picture's aspect. */
    private fun fit(width: Int, height: Int) {
        pictureWidth = width
        pictureHeight = height
        runOnUiThread { applyFit() }
    }

    private fun applyFit() {
        val width = pictureWidth
        val height = pictureHeight
        val availableWidth = root.width
        val availableHeight = root.height
        if (width <= 0 || height <= 0 || availableWidth <= 0 || availableHeight <= 0) return
        val scale = minOf(availableWidth.toFloat() / width, availableHeight.toFloat() / height)
        val params = surfaceView.layoutParams as FrameLayout.LayoutParams
        params.width = Math.round(width * scale)
        params.height = Math.round(height * scale)
        params.gravity = Gravity.CENTER
        surfaceView.layoutParams = params
    }

    /** The pen is out of the screen's reach: told once nothing followed what may be its leaving. */
    private val penGone = Runnable { session?.pens?.gone() }

    private fun penMayBeGone(view: View) {
        view.removeCallbacks(penGone)
        view.post(penGone)
    }

    // What comes to the window is written down before any view takes it: a pen that does not reach the PC shows where
    // it stops (hovering comes as a generic motion)
    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        session?.came(event)
        return super.dispatchTouchEvent(event)
    }

    override fun dispatchGenericMotionEvent(event: MotionEvent): Boolean {
        session?.came(event)
        return super.dispatchGenericMotionEvent(event)
    }

    private fun sendTouch(view: View, event: MotionEvent): Boolean {
        val active = session ?: return true
        // How a gesture is told is chosen when it starts and kept to its end
        if (event.actionMasked == MotionEvent.ACTION_DOWN) active.penGesture = active.sendsPen
        if (active.penGesture) {
            sendPenAndFingers(active, view, event)
            return true
        }
        val width = view.width
        val height = view.height
        fun send(action: Int, i: Int) = active.input(touch(active, action, event, i, width, height))
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                if (event.actionMasked == MotionEvent.ACTION_DOWN) active.stroke(view, event)
                send(DisplayProtocol.TOUCH_DOWN, event.actionIndex)
            }
            MotionEvent.ACTION_MOVE -> {
                for (i in 0 until event.pointerCount) send(DisplayProtocol.TOUCH_MOVE, i)
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP ->
                send(if (canceled(event)) DisplayProtocol.TOUCH_CANCEL else DisplayProtocol.TOUCH_UP, event.actionIndex)
            MotionEvent.ACTION_CANCEL -> {
                for (i in 0 until event.pointerCount) send(DisplayProtocol.TOUCH_CANCEL, i)
            }
        }
        return true
    }

    private fun sendPenAndFingers(active: Session, view: View, event: MotionEvent) {
        val pens = active.pens
        fun finger(action: Int, i: Int) = pens.finger(
            action, event.getPointerId(i),
            DisplayProtocol.normalize(event.getX(i), view.width), DisplayProtocol.normalize(event.getY(i), view.height),
        )
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                if (event.actionMasked == MotionEvent.ACTION_DOWN) {
                    active.stroke(view, event)
                    pens.start()
                }
                val i = event.actionIndex
                if (!isPen(event, i)) return finger(DisplayProtocol.TOUCH_DOWN, i)
                view.removeCallbacks(penGone)
                pens.penDown(penSample(view, event, i))
            }
            MotionEvent.ACTION_MOVE -> for (i in 0 until event.pointerCount) {
                if (isPen(event, i)) {
                    // Every sample of the pen, for the line it draws
                    for (h in 0 until event.historySize) pens.penMove(penSample(view, event, i, h))
                    pens.penMove(penSample(view, event, i))
                } else {
                    finger(DisplayProtocol.TOUCH_MOVE, i)
                }
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> {
                val i = event.actionIndex
                if (!isPen(event, i)) {
                    return finger(if (canceled(event)) DisplayProtocol.TOUCH_CANCEL else DisplayProtocol.TOUCH_UP, i)
                }
                pens.penUp(penSample(view, event, i), canceled(event))
                // Lifted out of reach at once, or with a pen that does not hover: no hover follows then
                penMayBeGone(view)
            }
            MotionEvent.ACTION_CANCEL -> pens.cancel()
        }
    }

    private fun sendHover(view: View, event: MotionEvent): Boolean {
        val active = session ?: return false
        if (!active.sendsPen || !isPen(event, 0)) return false
        when (event.actionMasked) {
            MotionEvent.ACTION_HOVER_ENTER, MotionEvent.ACTION_HOVER_MOVE -> {
                view.removeCallbacks(penGone)
                for (h in 0 until event.historySize) active.pens.hover(penSample(view, event, 0, h))
                active.pens.hover(penSample(view, event, 0))
            }
            // Also just before the pen comes down, whose event removes this again
            MotionEvent.ACTION_HOVER_EXIT -> penMayBeGone(view)
            else -> return false
        }
        return true
    }

    private fun isPen(event: MotionEvent, i: Int): Boolean =
        event.getToolType(i).let { it == MotionEvent.TOOL_TYPE_STYLUS || it == MotionEvent.TOOL_TYPE_ERASER }

    /** Android says the pointer that goes up was not meant (a palm). */
    private fun canceled(event: MotionEvent): Boolean =
        Build.VERSION.SDK_INT >= 33 && event.flags and MotionEvent.FLAG_CANCELED != 0

    /** What the pen at [i] of [event] says, now or in the sample [h] before. */
    private fun penSample(view: View, event: MotionEvent, i: Int, h: Int? = null) = DisplayProtocol.PenSample(
        x = DisplayProtocol.normalize(if (h == null) event.getX(i) else event.getHistoricalX(i, h), view.width),
        y = DisplayProtocol.normalize(if (h == null) event.getY(i) else event.getHistoricalY(i, h), view.height),
        pressure = if (h == null) event.getPressure(i) else event.getHistoricalPressure(i, h),
        tilt = if (h == null) {
            event.getAxisValue(MotionEvent.AXIS_TILT, i)
        } else {
            event.getHistoricalAxisValue(MotionEvent.AXIS_TILT, i, h)
        },
        orientation = if (h == null) event.getOrientation(i) else event.getHistoricalOrientation(i, h),
        eraser = event.getToolType(i) == MotionEvent.TOOL_TYPE_ERASER,
        button = event.buttonState and MotionEvent.BUTTON_STYLUS_PRIMARY != 0,
        button2 = event.buttonState and MotionEvent.BUTTON_STYLUS_SECONDARY != 0,
    )

    private fun touch(active: Session, action: Int, event: MotionEvent, index: Int, width: Int, height: Int): ByteArray {
        val pointer = event.getPointerId(index)
        val x = DisplayProtocol.normalize(event.getX(index), width)
        val y = DisplayProtocol.normalize(event.getY(index), height)
        if (active.tune?.measuring != true) return DisplayProtocol.touch(action, pointer, x, y)
        // eventTime is on the clock of System.nanoTime, in milliseconds
        return DisplayProtocol.measuredTouch(
            action, pointer, x, y, event.eventTime * 1_000_000, System.nanoTime(), event.getToolType(index),
            event.getPressure(index), event.getAxisValue(MotionEvent.AXIS_TILT, index), active.unbuffered,
        )
    }

    @Suppress("DEPRECATION")
    private fun screen(): Display? = if (Build.VERSION.SDK_INT >= 30) display else windowManager.defaultDisplay

    /** The Hz of the use, which the PC says with the picture's size; 0: not said yet. */
    private var useHz = 0

    /**
     * Asks for the rate the extra screen is shown at ([DisplayRefresh]) in the screen's resolution, or for the
     * fastest one ([highest]). The wish is this window's: it holds while this screen is in front and ends with it.
     */
    private fun preferRefresh(highest: Boolean = false) {
        if (useHz == 0 && !highest) return
        val screen = screen() ?: return
        val now = screen.mode
        val modes = screen.supportedModes
            .filter { it.physicalWidth == now.physicalWidth && it.physicalHeight == now.physicalHeight }
        val rates = modes.map { it.refreshRate }
        val chosen = if (highest) DisplayRefresh.fastest(rates) else DisplayRefresh.choose(rates, useHz)
        val wanted = modes.getOrNull(chosen)?.modeId ?: return
        val attributes = window.attributes
        if (attributes.preferredDisplayModeId != wanted) {
            attributes.preferredDisplayModeId = wanted
            window.attributes = attributes
        }
    }

    /** What a log needs to know of this device, for the PC's too. */
    private fun facts(): String {
        val screen = screen()
        val modes = screen?.supportedModes?.joinToString { "${it.physicalWidth}x${it.physicalHeight}@${it.refreshRate.toInt()}" }
        val chip = if (Build.VERSION.SDK_INT >= 31) "${Build.SOC_MANUFACTURER} ${Build.SOC_MODEL}" else Build.HARDWARE
        val pens = penDevices().joinToString()
        val setting = PenSetting.read(this)?.let {
            fun on(value: Boolean) = if (value) "on" else "off"
            ", high refresh list ${on(it.listed)}, pen everywhere ${on(it.everywhere)}, refresh kind ${it.mode.toInt()}"
        }.orEmpty()
        val version = packageManager.getPackageInfo(packageName, 0).versionName
        return "${Build.MANUFACTURER} ${Build.MODEL}, Android ${Build.VERSION.RELEASE}, chip $chip, Pinohub $version, " +
            "screen ${screen?.refreshRate?.toInt()} Hz now of $modes, pen input: ${pens.ifEmpty { "none told" }}$setting"
    }

    @Suppress("DEPRECATION")
    private fun hideBars() {
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false)
            window.insetsController?.let {
                it.hide(android.view.WindowInsets.Type.systemBars())
                it.systemBarsBehavior = android.view.WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            }
        } else {
            window.decorView.systemUiVisibility = (
                View.SYSTEM_UI_FLAG_LAYOUT_STABLE or
                    View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION or
                    View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN or
                    View.SYSTEM_UI_FLAG_HIDE_NAVIGATION or
                    View.SYSTEM_UI_FLAG_FULLSCREEN or
                    View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                )
        }
    }

    /** One connection to the PC: reads its frames, decodes the picture, and writes the touches. */
    private class Session(
        private val port: Int,
        private val holder: SurfaceHolder,
        private val activity: DisplayActivity,
    ) {
        @Volatile private var closed = false
        @Volatile private var socket: Socket? = null
        private val started = System.nanoTime()
        private var pictures = 0
        /** The decoder, and whether the screen is hidden, are changed under this lock (two threads). */
        private val decoderLock = Any()
        private var decoder: VideoDecoder? = null
        private var key = false
        private var pts = 0L
        private var frameStep = 16_667L
        /** The number of the picture that comes next, among those after the last size. */
        private var number = 0
        /** What the PC measures now (null: nothing). */
        @Volatile var tune: DisplayProtocol.Measure.Tune? = null
            private set
        private val records = PictureRecords { send(it) }
        private val bulk = BulkMeter()
        /** The stroke that goes on is taken without waiting for the screen's refresh (the screen's thread). */
        var unbuffered = false
            private set
        private var strokes = 0
        /** What the last decoder did, for the log. */
        private var decoded = "no picture"
        @Volatile var hidden = false
            private set
        /** The PC keeps the use while the screen is hidden (it says so with the picture's size). */
        @Volatile var keeps = false
            private set
        /** The PC takes the pen as a pen (it says so with the picture's size). */
        @Volatile private var takesPen = false
        /** The pen is told as a pen: not while measured, where the times go with the touches. */
        val sendsPen get() = takesPen && tune?.measuring != true
        /** The gesture that goes on is told as pen and fingers (the screen's thread). */
        var penGesture = false
        /** What of the pen and the fingers the PC has (the screen's thread). */
        val pens = PenAndFingers { input(it) }
        /** What came to the window and what the PC was told of it, for the logs. */
        private val trace = InputTrace()
        /** The screen's Hz while the picture is shown, for the logs. */
        private val hz = HzTally()
        private val lookAtHz = object : Runnable {
            override fun run() {
                if (closed || hidden) return
                val rate = activity.screen()?.refreshRate ?: return
                if (hz.add(Math.round(rate)) == FIRST_HZ_LINE_S) hz.line()?.let { note(it) }
                activity.root.postDelayed(this, 1000)
            }
        }
        private val outgoing = LinkedBlockingQueue<ByteArray>()
        private val reader = Thread({ readLoop() }, "display-read")
        private val writer = Thread({ writeLoop() }, "display-write")

        fun start() {
            reader.start()
        }

        fun send(frame: ByteArray) {
            if (!closed) outgoing.offer(frame)
        }

        /** A frame of the pen or of a finger. */
        fun input(frame: ByteArray) {
            trace.frame(frame)?.let { trace.told(it) }
            send(frame)
        }

        /** An event came to the window (the screen's thread). */
        fun came(event: MotionEvent) {
            val kind = when (event.actionMasked) {
                MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> "down"
                MotionEvent.ACTION_MOVE -> "move"
                MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> if (activity.canceled(event)) "canceled" else "up"
                MotionEvent.ACTION_CANCEL -> "cancel"
                MotionEvent.ACTION_HOVER_ENTER, MotionEvent.ACTION_HOVER_MOVE -> "hover"
                else -> return
            }
            // These two say something of every pointer, the rest of one
            val all = event.actionMasked == MotionEvent.ACTION_MOVE || event.actionMasked == MotionEvent.ACTION_CANCEL
            for (i in 0 until event.pointerCount) {
                if (!all && i != event.actionIndex) continue
                val seen = InputTrace.Seen(
                    kind, event.getToolType(i), event.device?.name ?: "no device", event.source,
                    event.getX(i), event.getY(i), event.getPressure(i), event.buttonState,
                )
                trace.came(seen)?.let { note(it) }
            }
        }

        /** A line for the logs of both sides. */
        private fun note(line: String) {
            AppLog.i(TAG, line, change = true)
            // Never before the hello, which is the first thing the PC reads
            synchronized(tellLock) { if (greeted) send(DisplayProtocol.info(line)) }
        }

        /**
         * A stroke starts: it is taken as it comes, without waiting for the screen's refresh. While the PC measures
         * the two ways, only every other one.
         */
        fun stroke(view: View, event: MotionEvent) {
            unbuffered = tune?.alternateUnbuffered != true || ++strokes % 2 == 1
            if (unbuffered) view.requestUnbufferedDispatch(event)
        }

        private fun measure(command: DisplayProtocol.Measure) {
            when (command) {
                is DisplayProtocol.Measure.Tune -> {
                    records.begin(command.generation)
                    tune = command.takeIf { it.flags != 0 }
                    AppLog.i(TAG, "measurement: flags ${command.flags}", change = true)
                    activity.runOnUiThread {
                        // While measured the pen is a finger: nothing of the pen stays on the PC
                        if (command.measuring) pens.reset()
                        activity.preferRefresh(command.maxRefresh)
                    }
                }
                is DisplayProtocol.Measure.Tap -> {
                    send(tap(DisplayProtocol.TOUCH_DOWN, command))
                    activity.root.postDelayed({ send(tap(DisplayProtocol.TOUCH_UP, command)) }, TAP_MS)
                }
            }
        }

        /** A touch that no finger made: the PC times what comes of it. */
        private fun tap(action: Int, at: DisplayProtocol.Measure.Tap): ByteArray {
            val now = System.nanoTime()
            return DisplayProtocol.measuredTouch(action, 0, at.x, at.y, now, now, DisplayProtocol.TOOL_TAP, 0f, 0f, false)
        }

        // The way up the PC was told last, and whether it was greeted yet (an orientation before the hello would
        // be the first thing it reads). Both under the lock, so that a turn is never told before the hello nor lost.
        private val tellLock = Any()
        private var told = false
        private var greeted = false

        private fun greet() {
            synchronized(tellLock) {
                told = activity.landscape()
                AppLog.i(TAG, "hello: landscape=$told", change = true)
                send(DisplayProtocol.hello(told))
                greeted = true
            }
            val facts = activity.facts()
            AppLog.i(TAG, facts, change = true)
            send(DisplayProtocol.info(facts))
        }

        /** The screen turned: the PC is told when it is another way up than it knows. */
        fun turned(landscape: Boolean) {
            synchronized(tellLock) {
                if (landscape == told) return
                told = landscape
                AppLog.i(TAG, "turned: landscape=$landscape greeted=$greeted", change = true)
                if (greeted) send(DisplayProtocol.orientation(landscape))
            }
        }

        /** Another app is in front: the decoder goes with the surface, and the PC is told to send no picture. */
        fun hide() {
            pens.reset()
            synchronized(decoderLock) {
                if (hidden || closed) return
                hidden = true
                releaseDecoder()
                // The resident service is what keeps this process going behind other apps
                AppLog.i(TAG, "hidden: the use stays (service: ${TunnelService.state}); the picture: $decoded", change = true)
            }
            listOfNotNull(trace.counts(), hz.line()).forEach { note(it) }
            send(DisplayProtocol.visibility(false))
        }

        /** Shown again: the PC sends the size and the picture anew. */
        fun show() {
            synchronized(decoderLock) {
                if (!hidden || closed) return
                hidden = false
                AppLog.i(TAG, "shown again", change = true)
            }
            send(DisplayProtocol.visibility(true))
        }

        private fun releaseDecoder() {
            decoder?.let {
                decoded = it.stats()
                it.close()
            }
            decoder = null
        }

        private fun configure(config: DisplayProtocol.Config) {
            AppLog.i(TAG, "picture: ${config.width}x${config.height} at ${config.fps}", change = true)
            keeps = config.keepsHidden
            takesPen = config.takesPen
            activity.runOnUiThread {
                activity.useHz = config.fps
                activity.preferRefresh(tune?.maxRefresh == true)
            }
            synchronized(decoderLock) {
                releaseDecoder()
                // What was on its way when the screen was hidden: the PC sends it again when it is shown
                if (hidden) return
                activity.fit(config.width, config.height)
                activity.waitForPicture(true)
                // What the decoder before this one still had will not be shown
                records.flush(System.nanoTime(), all = true)
                val measuring = tune?.takeIf { it.measuring }
                val made = VideoDecoder(
                    holder.surface, config.width, config.height,
                    lowLatencyKeys = !keysFailed,
                    records = if (measuring != null) records else null,
                ) { activity.waitForPicture(false) }
                decoder = made
                key = false
                pts = 0
                number = 0
                frameStep = 1_000_000L / config.fps
                val description = "${made.describe()}, low latency keys taken ${made.tookKeys}"
                AppLog.i(TAG, description, change = true)
                send(DisplayProtocol.info(description))
                activity.root.removeCallbacks(lookAtHz)
                activity.root.postDelayed(lookAtHz, 1000)
                // The measurement says which rate each of its ways ran at: the screen takes a moment to change
                measuring?.let { tune ->
                    activity.root.postDelayed({
                        val rate = activity.screen()?.refreshRate?.let { Math.round(it) }
                        note("at flags ${tune.flags}: the screen runs at $rate Hz")
                    }, 1000)
                }
            }
        }

        private fun draw(picture: ByteArray, receivedNs: Long) {
            synchronized(decoderLock) {
                val active = decoder ?: return
                val seq = number++
                // A picture to start from first: what comes before it cannot be decoded
                if (!key) {
                    if (!DisplayProtocol.isKeyFrame(picture)) return
                    key = true
                }
                try {
                    active.feed(picture, pts, seq, receivedNs)
                    if (active.tookKeys && active.stuck) return giveUp("it gives nothing back")
                } catch (e: Exception) {
                    if (!active.tookKeys) throw e
                    return giveUp("${e.javaClass.simpleName}: ${e.message}")
                }
                pictures++
                pts += frameStep
            }
        }

        /**
         * A decoder that took the low-latency keys and then failed: the next one is made without them. It needs a
         * picture to start from, which the PC sends with the size when a hidden screen is shown again, so the PC is
         * told that this one was hidden and is shown.
         */
        private fun giveUp(why: String) {
            keysFailed = true
            val line = "the decoder fails with the low-latency keys: $why"
            AppLog.w(TAG, line)
            send(DisplayProtocol.info(line))
            releaseDecoder()
            send(DisplayProtocol.visibility(false))
            send(DisplayProtocol.visibility(true))
        }

        /** Why this screen closed the session (empty: it did not). */
        @Volatile private var closedWhy = ""

        fun close(why: String) {
            if (closed) return
            closedWhy = why
            closed = true
            try {
                socket?.close()
            } catch (_: Exception) {
            }
            outgoing.offer(ByteArray(0))
            // The decoder is released by the reader, which is the one that feeds it
            reader.interrupt()
        }

        private fun readLoop() {
            // Why the session ended, for the log (when this screen closed it, closedWhy says why)
            var why = ""
            try {
                val connection = try {
                    Socket(InetAddress.getByName("127.0.0.1"), port)
                } catch (e: Exception) {
                    why = "the PC cannot be reached on port $port: ${e.message}"
                    throw e
                }
                connection.tcpNoDelay = true
                // The PC pings every 2 seconds: a connection that is silent for longer is gone (the cable broke)
                connection.soTimeout = DisplayProtocol.SILENCE_MS
                socket = connection
                if (closed) return
                writer.start()
                greet()
                val input = DataInputStream(connection.getInputStream().buffered(1 shl 16))
                while (!closed) {
                    val frame = DisplayProtocol.read(input)
                    if (frame == null) {
                        why = "the PC ended the connection"
                        break
                    }
                    when (frame.type) {
                        DisplayProtocol.CONFIG -> {
                            val config = DisplayProtocol.parseConfig(frame.payload)
                            if (config == null) {
                                why = "the PC sent a size that cannot be read"
                                break
                            }
                            configure(config)
                        }
                        DisplayProtocol.VIDEO -> draw(frame.payload, System.nanoTime())
                        DisplayProtocol.SYNC -> if (frame.payload.size >= 8) {
                            val got = System.nanoTime()
                            send(DisplayProtocol.pong(frame.payload, got, System.nanoTime()))
                            records.flush(System.nanoTime(), all = false)
                        }
                        DisplayProtocol.MEASURE -> DisplayProtocol.parseMeasure(frame.payload)?.let { measure(it) }
                        DisplayProtocol.BULK -> bulk.take(frame.payload, System.nanoTime())?.let { send(it) }
                    }
                }
            } catch (_: SocketTimeoutException) {
                if (!closed) why = "nothing from the PC for ${DisplayProtocol.SILENCE_MS / 1000} s"
            } catch (e: Exception) {
                // The PC went away, or the session was closed here
                if (!closed && why.isEmpty()) why = "the connection broke: ${e.javaClass.simpleName}: ${e.message}"
            } finally {
                synchronized(decoderLock) { releaseDecoder() }
                val seconds = (System.nanoTime() - started) / 1_000_000_000
                val reason = closedWhy.ifEmpty { why }.ifEmpty { "closed here" }
                AppLog.i(TAG, "the session ended ($reason) after $seconds s: $pictures pictures; the last size: $decoded", change = true)
                listOfNotNull(trace.counts(), hz.line()).forEach { AppLog.i(TAG, it, change = true) }
                closed = true
                outgoing.offer(ByteArray(0))
                try {
                    socket?.close()
                } catch (_: Exception) {
                }
                // The PC went away: the screen goes with it (unless a newer session has taken its place)
                activity.runOnUiThread {
                    if (activity.session === this && !activity.isFinishing) activity.finishAndRemoveTask()
                }
            }
        }

        private fun writeLoop() {
            try {
                val output = socket?.getOutputStream() ?: return
                while (!closed) {
                    // Nothing to say for a while: a ping, so that the PC hears the cable is whole
                    val bytes = outgoing.poll(DisplayProtocol.PING_EVERY_MS, TimeUnit.MILLISECONDS) ?: DisplayProtocol.ping()
                    if (bytes.isEmpty()) break
                    DisplayProtocol.write(output, bytes)
                }
            } catch (_: Exception) {
            }
        }
    }

    companion object {
        const val EXTRA_PORT = "port"
        private const val TAG = "DisplayActivity"

        /** A decoder here failed after it took the low-latency keys: the ones after it are made without them. */
        @Volatile private var keysFailed = false

        /** How long a tap of the measurement is down. */
        private const val TAP_MS = 50L

        /** The first line of the screen's Hz comes after this many seconds of the picture; the next ones when it goes. */
        private const val FIRST_HZ_LINE_S = 10
    }
}

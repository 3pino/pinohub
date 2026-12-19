package dev.pinohub.hub.display

import android.app.Activity
import android.content.Intent
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import android.view.Gravity
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.WindowManager
import android.widget.FrameLayout
import java.io.DataInputStream
import java.net.InetAddress
import java.net.Socket
import java.util.concurrent.LinkedBlockingQueue

/**
 * The PC's extra screen (docs/display.md). The PC starts it with `adb shell am start -n
 * dev.pinohub.app/dev.pinohub.hub.display.DisplayActivity --ei port <port>` and listens on that port; `adb reverse`
 * makes it reachable here. The screen shows the PC's picture and sends the touches back.
 *
 * Leaving the screen (Home, the PC's end) ends the session: the PC takes the extra screen away with it.
 */
class DisplayActivity : Activity(), SurfaceHolder.Callback {
    private lateinit var root: FrameLayout
    private lateinit var surfaceView: SurfaceView
    private var port = 0
    private var session: Session? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        if (Build.VERSION.SDK_INT >= 27) {
            setShowWhenLocked(true)
            setTurnScreenOn(true)
        }
        root = FrameLayout(this).apply { setBackgroundColor(Color.BLACK) }
        surfaceView = SurfaceView(this)
        surfaceView.holder.addCallback(this)
        surfaceView.setOnTouchListener { view, event -> sendTouch(view, event) }
        root.addView(surfaceView, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT, Gravity.CENTER))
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
            end()
            if (surfaceView.holder.surface.isValid) begin(surfaceView.holder)
        }
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) hideBars()
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        begin(holder)
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {}

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        end()
    }

    override fun onStop() {
        super.onStop()
        end()
        if (!isFinishing) finish()
    }

    override fun onDestroy() {
        end()
        super.onDestroy()
    }

    private fun begin(holder: SurfaceHolder) {
        if (session != null || port <= 0) return
        session = Session(port, holder, this).also { it.start() }
    }

    private fun end() {
        // Forget the session before closing it: its end must not finish this screen again
        val old = session
        session = null
        old?.close()
    }

    /** The picture keeps its shape: the view is as large as it can be inside the screen with the picture's aspect. */
    private fun fit(width: Int, height: Int) {
        runOnUiThread {
            val availableWidth = root.width
            val availableHeight = root.height
            if (availableWidth <= 0 || availableHeight <= 0) return@runOnUiThread
            val scale = minOf(availableWidth.toFloat() / width, availableHeight.toFloat() / height)
            val params = surfaceView.layoutParams as FrameLayout.LayoutParams
            params.width = Math.round(width * scale)
            params.height = Math.round(height * scale)
            params.gravity = Gravity.CENTER
            surfaceView.layoutParams = params
        }
    }

    private fun sendTouch(view: View, event: MotionEvent): Boolean {
        val active = session ?: return true
        val width = view.width
        val height = view.height
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                val i = event.actionIndex
                active.send(touch(DisplayProtocol.TOUCH_DOWN, event, i, width, height))
            }
            MotionEvent.ACTION_MOVE -> {
                for (i in 0 until event.pointerCount) {
                    active.send(touch(DisplayProtocol.TOUCH_MOVE, event, i, width, height))
                }
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> {
                val i = event.actionIndex
                active.send(touch(DisplayProtocol.TOUCH_UP, event, i, width, height))
            }
            MotionEvent.ACTION_CANCEL -> {
                for (i in 0 until event.pointerCount) {
                    active.send(touch(DisplayProtocol.TOUCH_CANCEL, event, i, width, height))
                }
            }
        }
        return true
    }

    private fun touch(action: Int, event: MotionEvent, index: Int, width: Int, height: Int): ByteArray =
        DisplayProtocol.touch(
            action,
            event.getPointerId(index),
            DisplayProtocol.normalize(event.getX(index), width),
            DisplayProtocol.normalize(event.getY(index), height),
        )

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
        private var decoder: VideoDecoder? = null
        private val outgoing = LinkedBlockingQueue<ByteArray>()
        private val reader = Thread({ readLoop() }, "display-read")
        private val writer = Thread({ writeLoop() }, "display-write")

        fun start() {
            reader.start()
        }

        fun send(frame: ByteArray) {
            if (!closed) outgoing.offer(frame)
        }

        fun close() {
            if (closed) return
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
            var key = false
            var pts = 0L
            try {
                val connection = Socket(InetAddress.getByName("127.0.0.1"), port)
                connection.tcpNoDelay = true
                socket = connection
                if (closed) return
                writer.start()
                send(DisplayProtocol.hello())
                val input = DataInputStream(connection.getInputStream().buffered(1 shl 16))
                while (!closed) {
                    val frame = DisplayProtocol.read(input) ?: break
                    when (frame.type) {
                        DisplayProtocol.CONFIG -> {
                            val config = DisplayProtocol.parseConfig(frame.payload) ?: break
                            decoder?.close()
                            activity.fit(config.width, config.height)
                            decoder = VideoDecoder(holder.surface, config.width, config.height)
                            key = false
                            pts = 0
                            frameStep = 1_000_000L / config.fps
                        }
                        DisplayProtocol.VIDEO -> {
                            val active = decoder ?: continue
                            // A picture to start from first: what comes before it cannot be decoded
                            if (!key) {
                                if (!DisplayProtocol.isKeyFrame(frame.payload)) continue
                                key = true
                            }
                            active.feed(frame.payload, pts)
                            pts += frameStep
                        }
                    }
                }
            } catch (_: Exception) {
                // The PC went away, or the session was closed
            } finally {
                decoder?.close()
                decoder = null
                closed = true
                outgoing.offer(ByteArray(0))
                try {
                    socket?.close()
                } catch (_: Exception) {
                }
                // The PC went away: the screen goes with it (unless a newer session has taken its place)
                activity.runOnUiThread {
                    if (activity.session === this && !activity.isFinishing) activity.finish()
                }
            }
        }

        private var frameStep = 16_667L

        private fun writeLoop() {
            try {
                val output = socket?.getOutputStream() ?: return
                while (!closed) {
                    val bytes = outgoing.take()
                    if (bytes.isEmpty()) break
                    DisplayProtocol.write(output, bytes)
                }
            } catch (_: Exception) {
            }
        }
    }

    companion object {
        const val EXTRA_PORT = "port"
    }
}

package dev.pinohub.hub.display

/**
 * What a PC that takes the pen is told of the screen: the pen as PEN, the fingers as TOUCH. A hand that rests on the
 * screen to write is not a finger: a finger that comes down while the pen is near is not told, and the ones that are
 * down are taken back when the pen comes down. While one of those stays, the ones that come down are not told either:
 * Android tells no hover while something touches, so a pen lifted over a resting hand looks gone. The screen's thread
 * only.
 */
class PenAndFingers(private val send: (ByteArray) -> Unit) {
    /** The fingers the PC has as down, at the place it was told last. */
    private val fingers = LinkedHashMap<Int, Pair<Int, Int>>()

    /** The contacts that are down and are no fingers because of the pen. */
    private val hand = HashSet<Int>()

    /** The pen is on the screen. */
    private var down = false

    /** What was told last of the pen, while the PC has it near. */
    private var near: DisplayProtocol.PenSample? = null

    /** [action] is one of TOUCH_DOWN..TOUCH_CANCEL. */
    fun finger(action: Int, id: Int, x: Int, y: Int) {
        val known = when (action) {
            DisplayProtocol.TOUCH_DOWN -> (near == null && hand.isEmpty()).also { if (!it) hand.add(id) }
            DisplayProtocol.TOUCH_MOVE -> id in fingers
            else -> {
                hand.remove(id)
                fingers.remove(id) != null
            }
        }
        if (!known) return
        if (action == DisplayProtocol.TOUCH_DOWN || action == DisplayProtocol.TOUCH_MOVE) fingers[id] = x to y
        send(DisplayProtocol.touch(action, id, x, y))
    }

    fun penDown(sample: DisplayProtocol.PenSample) {
        hand.addAll(fingers.keys)
        cancelFingers()
        down = true
        tell(DisplayProtocol.PEN_DOWN, sample)
    }

    fun penMove(sample: DisplayProtocol.PenSample) {
        if (down) tell(DisplayProtocol.PEN_MOVE, sample)
    }

    /** [canceled]: Android says the contact was not meant. */
    fun penUp(sample: DisplayProtocol.PenSample, canceled: Boolean) {
        if (!down) return
        down = false
        tell(if (canceled) DisplayProtocol.PEN_CANCEL else DisplayProtocol.PEN_UP, sample)
        if (canceled) near = null
    }

    fun hover(sample: DisplayProtocol.PenSample) {
        down = false
        tell(DisplayProtocol.PEN_HOVER, sample)
    }

    /** The pen is out of the screen's reach: nothing followed its lifting or the end of its hover. */
    fun gone() {
        if (down) return
        val last = near ?: return
        tell(DisplayProtocol.PEN_LEAVE, last)
        near = null
    }

    /** A gesture starts, with nothing else on the screen: what one before it left is taken back (events can be lost). */
    fun start() = cancel()

    /** Android takes the gesture back. A pen that only hovers is no part of it. */
    fun cancel() {
        cancelFingers()
        hand.clear()
        if (!down) return
        down = false
        near?.let { tell(DisplayProtocol.PEN_CANCEL, it) }
        near = null
    }

    /** Nothing of it stays on the PC. */
    fun reset() {
        cancel()
        gone()
    }

    private fun cancelFingers() {
        for ((id, at) in fingers) send(DisplayProtocol.touch(DisplayProtocol.TOUCH_CANCEL, id, at.first, at.second))
        fingers.clear()
    }

    private fun tell(action: Int, sample: DisplayProtocol.PenSample) {
        near = sample
        send(DisplayProtocol.pen(action, sample))
    }
}

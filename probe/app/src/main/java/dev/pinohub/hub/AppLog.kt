package dev.pinohub.hub

/** Stand-in for the hub's log: to logcat only. */
object AppLog {
    private fun write(line: String) {
        android.util.Log.i("CopyProbe", line)
    }

    fun i(tag: String, msg: String, change: Boolean = false) = write("$tag: $msg")

    fun w(tag: String, msg: String, t: Throwable? = null, withMessage: Boolean = false, change: Boolean = false) =
        write("$tag: $msg ${t?.javaClass?.simpleName ?: ""}")
}

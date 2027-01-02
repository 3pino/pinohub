package dev.pinohub.hub.share

/** One source's connection. */
interface ShareLink {
    fun close()

    /** Gives the input back, if it is here. */
    fun takeBack()
}

/**
 * The sources' connections, one for each certificate. The input here is that of the source which last brought it:
 * two PCs which are both on do not push each other out.
 */
class ShareLinks<L : ShareLink> {
    private val links = HashMap<String, L>()

    /** A new connection of [cert] takes the place of the one it had. */
    fun add(cert: String, link: L) {
        val before = synchronized(this) { links.put(cert, link) }
        if (before !== link) before?.close()
    }

    @Synchronized
    fun remove(cert: String, link: L) {
        if (links[cert] === link) links.remove(cert)
    }

    /** [link]'s source brings its input here with [bring]: the others give theirs back first. */
    @Synchronized
    fun enter(link: L, bring: () -> Unit) {
        links.values.filter { it !== link }.forEach { it.takeBack() }
        bring()
    }

    /** Closes the connections of the certificates which [keep] does not hold for. */
    fun closeUnless(keep: (String) -> Boolean) {
        val gone = synchronized(this) {
            val gone = links.filterKeys { !keep(it) }
            gone.keys.forEach(links::remove)
            gone.values
        }
        gone.forEach { it.close() }
    }

    fun closeAll() = closeUnless { false }
}

package dev.pinohub.hub.sync

import java.io.File

/**
 * Between the folders which the system's picker and file manager name (document ids) and the paths which the sync
 * works on. Only the providers of the device's storage name folders which have a path.
 */
internal object FolderPath {
    const val STORAGE = "com.android.externalstorage.documents"
    private const val DOWNLOADS = "com.android.providers.downloads.documents"

    /** The folder of a picked tree; null: not a folder of the device's storage. */
    fun of(authority: String?, id: String, primary: File, storage: File = File("/storage")): File? {
        val path = when (authority) {
            STORAGE -> {
                val volume = id.substringBefore(':', "")
                val rest = id.substringAfter(':')
                val root = when (volume) {
                    "" -> return null
                    "primary" -> primary
                    "home" -> File(primary, "Documents")
                    else -> File(storage, volume)
                }
                if (rest.isEmpty()) root else File(root, rest)
            }
            DOWNLOADS -> when {
                id == "downloads" -> File(primary, "Download")
                id.startsWith("raw:/") -> File(id.removePrefix("raw:"))
                else -> return null
            }
            else -> return null
        }
        return path.takeIf { file -> file.path.split('/').none { it == ".." } }
    }

    /** The id under which [STORAGE] names [folder]; null: it is on none of the storages. */
    fun id(folder: File, primary: File, storage: File = File("/storage")): String? {
        fun under(root: File): String? = when {
            folder.path == root.path -> ""
            folder.path.startsWith(root.path + "/") -> folder.path.substring(root.path.length + 1)
            else -> null
        }
        under(primary)?.let { return "primary:$it" }
        val rest = under(storage)?.takeIf { it.isNotEmpty() } ?: return null
        val volume = rest.substringBefore('/')
        return "$volume:${rest.substringAfter('/', "")}"
    }
}

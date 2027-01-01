package dev.pinohub.hub.data

import java.io.IOException
import java.nio.file.FileVisitResult
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.NoSuchFileException
import java.nio.file.Path
import java.nio.file.SimpleFileVisitor
import java.nio.file.attribute.BasicFileAttributes

/**
 * Removes named entries of the old folder [top] (development/data.md, "古い場所の削除"). A removal cannot be undone:
 * nothing goes which is a link, or is below one, and a link inside a removed folder goes without what it leads to.
 */
internal class OldFiles(private val top: Path) {
    var removed = 0
        private set

    /** There, and left where it is. */
    var left = 0
        private set

    /** The errors' class names: a message can quote a path. */
    val failed = mutableListOf<String>()

    /** [ready]: what replaced it is there and readable. */
    fun file(name: String, ready: Boolean = true) = remove(top.resolve(name), ready, folder = false)

    /** With what is in it: only for a folder which the app alone makes. */
    fun folder(name: String, ready: Boolean = true) = remove(top.resolve(name), ready, folder = true)

    /** Only when nothing is in it: for a folder which may hold files of the user's. */
    fun emptyFolder(name: String) = removeIfEmpty(top.resolve(name))

    /** [top] itself, once nothing is left in it. */
    fun emptied() = removeIfEmpty(top)

    private fun removeIfEmpty(folder: Path) {
        if (!Files.isDirectory(folder, LinkOption.NOFOLLOW_LINKS)) return
        attempt {
            if (Files.newDirectoryStream(folder).use { it.iterator().hasNext() }) left++ else delete(folder)
        }
    }

    private fun remove(path: Path, ready: Boolean, folder: Boolean) {
        if (!Files.exists(path, LinkOption.NOFOLLOW_LINKS)) return
        val fits = folder == Files.isDirectory(path, LinkOption.NOFOLLOW_LINKS)
        if (!ready || !fits || Files.isSymbolicLink(top) || Files.isSymbolicLink(path)) {
            left++
            return
        }
        attempt {
            if (folder) deleteTree(path) else delete(path)
        }
    }

    private fun delete(path: Path) {
        Files.delete(path)
        removed++
    }

    private fun deleteTree(folder: Path) {
        // Links are not followed: one is visited as a file
        Files.walkFileTree(
            folder,
            object : SimpleFileVisitor<Path>() {
                override fun visitFile(file: Path, attrs: BasicFileAttributes): FileVisitResult {
                    Files.delete(file)
                    return FileVisitResult.CONTINUE
                }

                override fun postVisitDirectory(dir: Path, exc: IOException?): FileVisitResult {
                    if (exc != null) throw exc
                    Files.delete(dir)
                    return FileVisitResult.CONTINUE
                }
            },
        )
        removed++
    }

    private inline fun attempt(removal: () -> Unit) {
        try {
            removal()
        } catch (_: NoSuchFileException) {
        } catch (e: IOException) {
            failed.add(e.javaClass.simpleName)
        }
    }
}

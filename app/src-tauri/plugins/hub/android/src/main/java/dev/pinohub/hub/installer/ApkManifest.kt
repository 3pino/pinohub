package dev.pinohub.hub.installer

import java.io.IOException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.zip.Inflater

/**
 * The package and version of an APK, read through byte ranges of the file: AdGuard's and AdGuard VPN's official
 * download links publish no version number, and their APKs are tens of MB ([CompanionUpdates]). Only the zip's directory
 * and `AndroidManifest.xml` are read (a few hundred KB). Nothing read here is trusted: the whole file is checked before
 * it is installed. No Android API, so it is tested on the JVM.
 */
object ApkManifest {
    data class Info(val pkg: String, val versionCode: Long, val versionName: String)

    /** The APK's bytes: [length] of them from [offset]. */
    fun interface Bytes {
        fun range(offset: Long, length: Int): ByteArray
    }

    private const val NAME = "AndroidManifest.xml"
    private const val MAX_DIRECTORY = 16L * 1024 * 1024
    private const val MAX_MANIFEST = 4 * 1024 * 1024

    /** The end of central directory record, with the longest comment it may carry. */
    private const val END_SIZE = 22
    private const val MAX_COMMENT = 0xffff

    private const val VERSION_CODE = 0x0101021b
    private const val VERSION_NAME = 0x0101021c
    private const val VERSION_CODE_MAJOR = 0x01010576

    /** Reads the APK of [size] bytes. */
    fun read(size: Long, apk: Bytes): Info = try {
        parse(manifest(size, apk))
    } catch (e: IOException) {
        throw e
    } catch (e: Exception) {
        // An index out of the file, a broken deflate stream: not an APK as expected
        throw IOException("unreadable APK: ${e.javaClass.simpleName}")
    }

    /** `AndroidManifest.xml`, uncompressed. */
    private fun manifest(size: Long, apk: Bytes): ByteArray {
        val tailSize = minOf(size, (END_SIZE + MAX_COMMENT).toLong()).toInt()
        if (tailSize < END_SIZE) throw IOException("not a zip")
        val tail = le(apk.range(size - tailSize, tailSize))
        val end = (tailSize - END_SIZE downTo 0).firstOrNull {
            tail.getInt(it) == 0x06054b50 && it + END_SIZE + tail.u16(it + 20) == tailSize
        } ?: throw IOException("not a zip")
        val directorySize = tail.u32(end + 12)
        val directoryOffset = tail.u32(end + 16)
        if (directorySize > MAX_DIRECTORY || directoryOffset + directorySize > size) throw IOException("bad zip directory")

        val directory = le(apk.range(directoryOffset, directorySize.toInt()))
        var at = 0
        while (at + 46 <= directory.capacity() && directory.getInt(at) == 0x02014b50) {
            val nameLength = directory.u16(at + 28)
            val next = at + 46 + nameLength + directory.u16(at + 30) + directory.u16(at + 32)
            if (String(directory.array(), at + 46, nameLength, Charsets.UTF_8) == NAME) {
                val method = directory.u16(at + 10)
                val packed = directory.u32(at + 20)
                val unpacked = directory.u32(at + 24)
                if (packed > MAX_MANIFEST || unpacked > MAX_MANIFEST) throw IOException("manifest too large")
                // The file's own header: its extra field may differ from the directory's
                val local = directory.u32(at + 42)
                val header = le(apk.range(local, 30))
                if (header.getInt(0) != 0x04034b50) throw IOException("bad zip entry")
                val data = apk.range(local + 30 + header.u16(26) + header.u16(28), packed.toInt())
                return when (method) {
                    0 -> data
                    8 -> inflate(data, unpacked.toInt())
                    else -> throw IOException("compression $method")
                }
            }
            at = next
        }
        throw IOException("no $NAME")
    }

    private fun inflate(data: ByteArray, size: Int): ByteArray {
        val inflater = Inflater(true)
        try {
            inflater.setInput(data)
            val out = ByteArray(size)
            var done = 0
            while (done < size && !inflater.finished()) {
                val n = inflater.inflate(out, done, size - done)
                if (n == 0 && (inflater.needsInput() || inflater.needsDictionary())) break
                done += n
            }
            if (done != size) throw IOException("truncated manifest")
            return out
        } finally {
            inflater.end()
        }
    }

    /** Android's binary XML: the attributes of its first element, `<manifest>`. */
    private fun parse(xml: ByteArray): Info {
        val b = le(xml)
        if (b.u16(0) != 0x0003) throw IOException("not binary XML")
        var pool = -1
        var resources = IntArray(0)
        var at = b.u16(2)
        while (at + 8 <= xml.size) {
            val header = b.u16(at + 2)
            val size = b.u32(at + 4)
            if (size < 8 || at + size > xml.size) throw IOException("bad chunk")
            when (b.u16(at)) {
                0x0001 -> pool = at
                // The resource id of each attribute name, by its index in the strings
                0x0180 -> resources = IntArray(((size - header) / 4).toInt()) { b.getInt(at + header + 4 * it) }
                0x0102 -> return element(xml, pool, resources, at + header)
            }
            at += size.toInt()
        }
        throw IOException("no element")
    }

    private fun element(xml: ByteArray, pool: Int, resources: IntArray, ext: Int): Info {
        if (pool < 0) throw IOException("no strings")
        val b = le(xml)
        if (string(xml, pool, b.getInt(ext + 4)) != "manifest") throw IOException("not a manifest")
        var pkg = ""
        var code = 0L
        var major = 0L
        var name = ""
        val first = ext + b.u16(ext + 8)
        repeat(b.u16(ext + 12)) {
            val a = first + it * b.u16(ext + 10)
            val nameIndex = b.getInt(a + 4)
            val raw = b.getInt(a + 8)
            val data = b.getInt(a + 16)
            // A string value: its index is in rawValue, or in the typed data (type 3)
            val text = { if (raw >= 0) string(xml, pool, raw) else if (b.get(a + 15).toInt() == 3) string(xml, pool, data) else "" }
            when (resources.getOrElse(nameIndex) { 0 }) {
                VERSION_CODE -> code = data.toLong() and 0xffffffffL
                VERSION_CODE_MAJOR -> major = data.toLong() and 0xffffffffL
                VERSION_NAME -> name = text()
                0 -> if (string(xml, pool, nameIndex) == "package") pkg = text()
            }
        }
        if (pkg.isEmpty() || code == 0L) throw IOException("no package or version")
        return Info(pkg, (major shl 32) or code, name)
    }

    /** The string [index] of the pool at [pool]. */
    private fun string(xml: ByteArray, pool: Int, index: Int): String {
        val b = le(xml)
        if (index < 0 || index >= b.u32(pool + 8)) throw IOException("bad string index")
        val utf8 = b.getInt(pool + 16) and 0x100 != 0
        var at = pool + b.getInt(pool + 20) + b.getInt(pool + b.u16(pool + 2) + 4 * index)
        if (utf8) {
            // The length in UTF-16 units, then in bytes; each one or two bytes
            at += if (b.get(at).toInt() and 0x80 != 0) 2 else 1
            var length = b.get(at++).toInt() and 0xff
            if (length and 0x80 != 0) length = ((length and 0x7f) shl 8) or (b.get(at++).toInt() and 0xff)
            return String(xml, at, length, Charsets.UTF_8)
        }
        var length = b.u16(at)
        at += 2
        if (length and 0x8000 != 0) {
            length = ((length and 0x7fff) shl 16) or b.u16(at)
            at += 2
        }
        return String(xml, at, length * 2, Charsets.UTF_16LE)
    }

    private fun le(bytes: ByteArray): ByteBuffer = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)

    private fun ByteBuffer.u16(at: Int): Int = getShort(at).toInt() and 0xffff

    private fun ByteBuffer.u32(at: Int): Long = getInt(at).toLong() and 0xffffffffL
}

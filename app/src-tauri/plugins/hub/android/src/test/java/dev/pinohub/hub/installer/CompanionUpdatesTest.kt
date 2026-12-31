package dev.pinohub.hub.installer

import dev.pinohub.hub.Companions
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.Random
import java.util.zip.CRC32
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

class CompanionUpdatesTest {
    private val adguard = ApkManifest.Info("com.adguard.android", 42424005, "4.16.4")

    @Test
    fun readsThePackageAndVersionFromAPartOfTheApk() {
        for (utf8 in listOf(true, false)) {
            for (stored in listOf(true, false)) {
                val apk = apk(manifest(adguard, utf8), stored)
                var asked = 0
                val info = ApkManifest.read(apk.size.toLong()) { offset, length ->
                    asked += length
                    apk.copyOfRange(offset.toInt(), offset.toInt() + length)
                }
                assertEquals("utf8=$utf8 stored=$stored", adguard, info)
                // The directory, the manifest and the tail: not the megabyte before them
                assertTrue("$asked bytes", asked < 80_000)
            }
        }
    }

    @Test
    fun refusesWhatIsNotAnApk() {
        val junk = ByteArray(1000) { it.toByte() }
        assertThrows(IOException::class.java) { read(junk) }
        assertThrows(IOException::class.java) { read(ByteArray(3)) }
        assertThrows(IOException::class.java) { read(zip(listOf("classes.dex" to junk))) }
        assertThrows(IOException::class.java) { read(zip(listOf("AndroidManifest.xml" to junk))) }
    }

    @Test
    fun shizukuVersionNamesAreComparedByTheirNumbers() {
        assertEquals("13.6.0", CompanionUpdates.numbers("13.6.0.r1086.2650830c"))
        assertEquals("4.16", CompanionUpdates.numbers("4.16"))
    }

    @Test
    fun takesOnlyTheReleaseApkOfTheRepository() {
        val repo = "RikkaApps/Shizuku"
        val base = "https://github.com/$repo/releases/download/v13.6.0"
        val apk = "shizuku-v13.6.0.r1086.2650830c-release.apk"
        fun json(vararg assets: Pair<String, String>) = assets.joinToString(",", "{\"assets\":[", "]}") {
            "{\"name\":\"${it.first}\",\"browser_download_url\":\"${it.second}\"}"
        }
        assertEquals("$base/$apk", CompanionUpdates.releaseApk(repo, json("x.txt" to "$base/x.txt", apk to "$base/$apk")))
        assertNull(CompanionUpdates.releaseApk(repo, json(apk to "https://github.com/evil/Shizuku/releases/download/v1/$apk")))
        // Two of them: not guessed
        assertNull(CompanionUpdates.releaseApk(repo, json(apk to "$base/$apk", "other-release.apk" to "$base/other-release.apk")))
        assertNull(CompanionUpdates.releaseApk(repo, json()))
    }

    @Test
    fun everyCompanionHasAPinnedSigner() {
        assertEquals(listOf("shizuku", "adguard", "adguardVpn"), Companions.UPDATABLE.map { it.id })
        assertTrue(Companions.UPDATABLE.all { it.certSha256.matches(Regex("[0-9a-f]{64}")) })
        // Their ids are none of the catalog's: one `install_app` serves both
        assertTrue(Companions.UPDATABLE.none { Catalog.ENTRIES.any { e -> e.id == it.id } })
    }

    private fun read(apk: ByteArray) =
        ApkManifest.read(apk.size.toLong()) { offset, length -> apk.copyOfRange(offset.toInt(), offset.toInt() + length) }

    /** An APK with a megabyte before the manifest and, as a signed one, a comment at its end. */
    private fun apk(manifest: ByteArray, stored: Boolean): ByteArray {
        val dex = ByteArray(1 shl 20).also { Random(1).nextBytes(it) }
        return zip(listOf("classes.dex" to dex, "AndroidManifest.xml" to manifest, "res/a.png" to ByteArray(10)), stored, "signed")
    }

    private fun zip(files: List<Pair<String, ByteArray>>, stored: Boolean = false, comment: String? = null): ByteArray {
        val out = ByteArrayOutputStream()
        ZipOutputStream(out).use { zip ->
            comment?.let { zip.setComment(it) }
            for ((name, data) in files) {
                val entry = ZipEntry(name)
                if (stored) {
                    entry.method = ZipEntry.STORED
                    entry.size = data.size.toLong()
                    entry.crc = CRC32().apply { update(data) }.value
                }
                zip.putNextEntry(entry)
                zip.write(data)
                zip.closeEntry()
            }
        }
        return out.toByteArray()
    }

    /** Android's binary XML of `<manifest package=… android:versionCode=… android:versionName=…>`. */
    private fun manifest(info: ApkManifest.Info, utf8: Boolean): ByteArray {
        // The names with a resource id come first: the resource map is by their index
        val strings = listOf("versionCode", "versionName", "package", "manifest", info.pkg, info.versionName)
        val data = ByteArrayOutputStream()
        val offsets = strings.map { s ->
            val at = data.size()
            if (utf8) {
                val bytes = s.toByteArray()
                data.write(s.length)
                data.write(bytes.size)
                data.write(bytes)
                data.write(0)
            } else {
                data.write(s.length)
                data.write(0)
                data.write(s.toByteArray(Charsets.UTF_16LE))
                data.write(0)
                data.write(0)
            }
            at
        }
        while (data.size() % 4 != 0) data.write(0)
        val start = 28 + 4 * strings.size
        val pool = chunk(0x0001, 28, start + data.size()) {
            putInt(strings.size).putInt(0).putInt(if (utf8) 0x100 else 0).putInt(start).putInt(0)
            offsets.forEach { putInt(it) }
            put(data.toByteArray())
        }
        val map = chunk(0x0180, 8, 16) { putInt(0x0101021b).putInt(0x0101021c) }
        val element = chunk(0x0102, 16, 16 + 20 + 3 * 20) {
            putInt(1).putInt(-1)
            // ns, name, attributeStart, attributeSize, attributeCount, id, class, style
            putInt(-1).putInt(3).putShort(20).putShort(20).putShort(3).putShort(0).putShort(0).putShort(0)
            fun attribute(name: Int, raw: Int, type: Int, value: Int) {
                putInt(-1).putInt(name).putInt(raw).putShort(8).put(0).put(type.toByte()).putInt(value)
            }
            attribute(0, -1, 0x10, info.versionCode.toInt())
            attribute(1, 5, 0x03, 5)
            attribute(2, 4, 0x03, 4)
        }
        val body = pool + map + element
        return chunk(0x0003, 8, 8 + body.size) { put(body) }
    }

    private fun chunk(type: Int, header: Int, size: Int, fill: ByteBuffer.() -> Unit): ByteArray =
        ByteBuffer.allocate(size).order(ByteOrder.LITTLE_ENDIAN).apply {
            putShort(type.toShort()).putShort(header.toShort()).putInt(size)
            fill()
        }.array()
}

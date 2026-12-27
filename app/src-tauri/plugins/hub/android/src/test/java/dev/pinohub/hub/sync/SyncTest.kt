package dev.pinohub.hub.sync

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files

class SyncTest {
    private val primary = File("/storage/emulated/0")

    private fun picked(id: String, authority: String = FolderPath.STORAGE) = FolderPath.of(authority, id, primary)?.path

    @Test
    fun pickedFoldersHavePaths() {
        assertEquals("/storage/emulated/0/Documents/notes", picked("primary:Documents/notes"))
        assertEquals("/storage/emulated/0", picked("primary:"))
        assertEquals("/storage/emulated/0/Documents/notes", picked("home:notes"))
        assertEquals("/storage/1A2B-3C4D/DCIM", picked("1A2B-3C4D:DCIM"))
        val downloads = "com.android.providers.downloads.documents"
        assertEquals("/storage/emulated/0/Download", picked("downloads", downloads))
        assertEquals("/storage/emulated/0/Download/a", picked("raw:/storage/emulated/0/Download/a", downloads))
    }

    @Test
    fun whatHasNoPathIsRefused() {
        assertNull(picked("msf:12", "com.android.providers.downloads.documents"))
        assertNull(picked("primary:a", "com.google.android.apps.docs.storage"))
        assertNull(picked("nothing"))
        assertNull(picked("primary:a/../../.."))
    }

    @Test
    fun aFolderIsNamedAgainForTheFileManager() {
        assertEquals("primary:Documents/notes", FolderPath.id(File("/storage/emulated/0/Documents/notes"), primary))
        assertEquals("primary:", FolderPath.id(primary, primary))
        assertEquals("1A2B-3C4D:DCIM", FolderPath.id(File("/storage/1A2B-3C4D/DCIM"), primary))
        assertEquals("1A2B-3C4D:", FolderPath.id(File("/storage/1A2B-3C4D"), primary))
        assertNull(FolderPath.id(File("/data/data/x"), primary))
    }

    @Test
    fun openingTheSyncScreenHoldsNoProcessWithoutAFolder() {
        for (method in listOf("sync_status", "sync_server", "sync_add", "sync_cancel_add")) {
            assertEquals(method, true, SyncCore.keeping(method, folders = true))
        }
        // only opened: as it is
        assertNull(SyncCore.keeping("sync_server", folders = false))
        // a folder is being added
        assertEquals(true, SyncCore.keeping("sync_default_folder", folders = false))
        assertEquals(true, SyncCore.keeping("sync_add", folders = false))
        // and the adding was left
        assertEquals(false, SyncCore.keeping("sync_cancel_add", folders = false))
    }

    @Test
    fun theSyncRunsOnlyWithAFolder() {
        val dir = Files.createTempDirectory("sync").toFile()
        val list = File(dir, "folders.json")
        assertFalse(SyncCore.hasFolders(list))
        list.writeText("""{"folders":[]}""")
        assertFalse(SyncCore.hasFolders(list))
        list.writeText("""{"folders":[{"id":"f"}]}""")
        assertTrue(SyncCore.hasFolders(list))
        // A list which cannot be read may hold folders
        list.writeText("{")
        assertTrue(SyncCore.hasFolders(list))
        dir.deleteRecursively()
    }
}

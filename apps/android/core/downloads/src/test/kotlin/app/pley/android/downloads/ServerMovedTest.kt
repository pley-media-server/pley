package app.pley.android.downloads

import app.pley.android.data.DownloadState
import app.pley.android.model.ItemKind
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** A server found at another address keeps its downloads and the reports waiting for it. */
class ServerMovedTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val home = "http://192.168.1.20:7539"
    private val tailnet = "http://100.101.102.103:7539"

    private fun saved(server: String, itemId: Long) =
        Saved(server = server, userId = 2, itemId = itemId, fileId = itemId, kind = ItemKind.Movie, title = "Movie", addedAt = 0, state = DownloadState.Done)

    @Test
    fun downloadsFollowTheirServerAndStayAcrossRestarts() {
        val root = folder.newFolder("downloads")
        val store = DownloadStore(root)
        store.load()
        store.add(listOf(saved(home, 1), saved(home, 2), saved("http://nas:7539", 3)))
        val one = store.get(Key(home, 2, 1))!!
        store.mediaOf(one).apply { parentFile!!.mkdirs() }.writeText("video")

        store.moveServer(home, tailnet)

        assertEquals(listOf(tailnet, tailnet, "http://nas:7539"), store.all.value.map { it.server })
        val moved = store.get(Key(tailnet, 2, 1))!!
        assertEquals("video", store.mediaOf(moved).readText())
        assertFalse(store.dirOf(one).exists())
        // Once is enough: nothing left to move.
        store.moveServer(home, tailnet)

        val again = DownloadStore(root).apply { load() }
        assertEquals(DownloadState.Done, again.get(Key(tailnet, 2, 1))!!.state)
        assertTrue(again.mediaOf(again.get(Key(tailnet, 2, 1))!!).isFile)
    }

    @Test
    fun reportsWaitingForTheServerFollowIt() {
        val file = folder.root.resolve("reports.json")
        val reports = PendingReports(file)
        reports.add(PendingReport(server = home, userId = 2, itemId = 1, positionMs = 10_000, atMs = 1))

        reports.moveServer(home, tailnet)

        assertEquals(listOf(10_000L), PendingReports(file).of(tailnet, 2).map { it.positionMs })
        assertTrue(PendingReports(file).of(home, 2).isEmpty())
    }
}

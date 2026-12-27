package app.pley.android.data

import app.pley.android.model.FolderPage
import app.pley.android.model.ItemKind
import app.pley.android.model.ItemSummary
import app.pley.android.model.LibraryFolder
import app.pley.android.model.ServerEvent
import app.pley.android.network.LiveEvent
import app.pley.android.network.PleyApi
import app.pley.android.testing.data.TestData
import app.pley.android.testing.network.FakePleyApi
import java.io.File
import java.io.IOException
import java.util.Collections
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class LibraryFoldersTest {
    @get:Rule
    val folder = TemporaryFolder()

    /** A mixed library whose folder [SHORTS] has [folders] folders and [titles] titles, in the server's pages of 200. */
    private class Mixed(var folders: Int, var titles: Int, base: FakePleyApi = FakePleyApi(TestData.ISSUER)) : PleyApi by base {
        val asked: MutableList<Pair<String?, Int>> = Collections.synchronizedList(mutableListOf())
        var gate: CompletableDeferred<Unit>? = null
        var broken = false

        override suspend fun libraryFolder(libraryId: Long, folder: String?, offset: Int): FolderPage {
            asked += folder to offset
            if (folder == null) return FolderPage(listOf(LibraryFolder("Shorts", SHORTS)))
            val all = folders + titles
            val at = offset until minOf(offset + 200, all)
            val page = FolderPage(
                folders = at.filter { it < folders }.map { LibraryFolder("Reel $it", "$SHORTS/Reel $it") },
                items = at.filter { it >= folders }.map { ItemSummary(id = it - folders + 1L, libraryId = 4, kind = ItemKind.Movie, title = "Short $it") },
                more = at.last + 1 < all,
            )
            gate?.await()
            if (broken) throw IOException("no server")
            return page
        }
    }

    private suspend fun TestScope.open(mixed: Mixed, dir: File = folder.newFolder(), scope: CoroutineScope = backgroundScope): TestData {
        val data = TestData(this, dir, scope = scope)
        data.apiOf[2] = mixed
        data.signIn()
        data.useServer()
        data.graph.session
        testScheduler.runCurrent()
        return data
    }

    private fun sizes(seen: List<Loadable<FolderPage>>): List<Pair<Int, Int>> = seen.mapNotNull { it.valueOrNull }.map { it.folders.size to it.items.size }

    @Test
    fun `a folder comes a page at a time, its folders and titles counted together`() = runTest {
        val mixed = Mixed(folders = 5, titles = 425)
        val items = open(mixed).graph.libraryItems
        val seen = collect(items.folder(4, SHORTS))
        testScheduler.runCurrent()
        assertEquals(listOf(5 to 195), sizes(seen))

        items.moreOfFolder(4, SHORTS)
        items.moreOfFolder(4, SHORTS)
        // Read to its end, nothing more is asked for.
        items.moreOfFolder(4, SHORTS)

        assertEquals(listOf(5 to 195, 5 to 395, 5 to 425), sizes(seen))
        assertEquals((1L..425L).toList(), seen.last().valueOrNull!!.items.map { it.id })
        assertEquals(listOf<Pair<String?, Int>>(SHORTS to 0, SHORTS to 200, SHORTS to 400), mixed.asked)
        assertFalse(seen.last().valueOrNull!!.more)
    }

    @Test
    fun `a library that changed is read again where it shows, with as much as was shown`() = runTest {
        val mixed = Mixed(folders = 0, titles = 430)
        val data = open(mixed)
        data.graph.liveUpdates.start()
        val seen = collect(data.graph.libraryItems.folder(4, SHORTS))
        testScheduler.runCurrent()
        data.graph.libraryItems.moreOfFolder(4, SHORTS)

        mixed.asked.clear()
        mixed.titles = 431
        data.events.send(LiveEvent.Event(ServerEvent.LibraryChanged(9)))
        testScheduler.advanceTimeBy(2_000)
        testScheduler.runCurrent()
        assertEquals(emptyList<Any>(), mixed.asked)

        data.events.send(LiveEvent.Event(ServerEvent.LibraryChanged(4)))
        testScheduler.advanceTimeBy(2_000)
        testScheduler.runCurrent()
        assertEquals(listOf<Pair<String?, Int>>(SHORTS to 0, SHORTS to 200), mixed.asked)
        assertEquals(0 to 400, sizes(seen).last())
        assertTrue(seen.last().valueOrNull!!.more)
    }

    @Test
    fun `a page that comes while the folder is read again isn't lost`() = runTest {
        val mixed = Mixed(folders = 0, titles = 430)
        val data = open(mixed)
        data.graph.liveUpdates.start()
        val seen = collect(data.graph.libraryItems.folder(4, SHORTS))
        testScheduler.runCurrent()

        val gate = CompletableDeferred<Unit>()
        mixed.gate = gate
        data.events.send(LiveEvent.Event(ServerEvent.LibraryChanged(4)))
        testScheduler.advanceTimeBy(2_000)
        testScheduler.runCurrent()
        mixed.gate = null
        data.graph.libraryItems.moreOfFolder(4, SHORTS)
        assertEquals(0 to 400, sizes(seen).last())

        gate.complete(Unit)
        testScheduler.runCurrent()
        assertEquals(0 to 400, sizes(seen).last())
        assertTrue(seen.last() is Loadable.Ready)
    }

    @Test
    fun `a page after the folder was read again, shorter, is dropped`() = runTest {
        val mixed = Mixed(folders = 0, titles = 430)
        val data = open(mixed)
        data.graph.liveUpdates.start()
        val seen = collect(data.graph.libraryItems.folder(4, SHORTS))
        testScheduler.runCurrent()

        val gate = CompletableDeferred<Unit>()
        mixed.gate = gate
        val more = launch { data.graph.libraryItems.moreOfFolder(4, SHORTS) }
        testScheduler.runCurrent()
        mixed.gate = null
        mixed.titles = 3
        data.events.send(LiveEvent.Event(ServerEvent.LibraryChanged(4)))
        testScheduler.advanceTimeBy(2_000)
        testScheduler.runCurrent()
        gate.complete(Unit)
        more.join()

        assertEquals(0 to 3, sizes(seen).last())
    }

    @Test
    fun `a page that doesn't come leaves what shows, and is thrown`() = runTest {
        val mixed = Mixed(folders = 0, titles = 300)
        val items = open(mixed).graph.libraryItems
        val seen = collect(items.folder(4, SHORTS))
        testScheduler.runCurrent()
        mixed.broken = true

        try {
            items.moreOfFolder(4, SHORTS)
            fail("no server")
        } catch (_: IOException) {
        }

        assertTrue(seen.last() is Loadable.Ready)
        assertEquals(0 to 200, sizes(seen).last())
    }

    @Test
    fun `each folder is kept on its own, its first page for the next start`() = runTest {
        val dir = folder.newFolder()
        val run = appRun()
        val first = open(Mixed(folders = 5, titles = 425), dir, run)
        collect(first.graph.libraryItems.folder(4, null), run)
        collect(first.graph.libraryItems.folder(4, SHORTS), run)
        testScheduler.runCurrent()
        first.graph.libraryItems.moreOfFolder(4, SHORTS)
        testScheduler.runCurrent()
        run.coroutineContext[kotlinx.coroutines.Job]!!.cancel()

        val gone = Mixed(folders = 5, titles = 425).apply { broken = true }
        val next = open(gone, dir)
        val seen = collect(next.graph.libraryItems.folder(4, SHORTS))
        testScheduler.runCurrent()
        val shown = seen.last().valueOrNull!!
        assertEquals(5 to 195, shown.folders.size to shown.items.size)
        assertTrue(shown.more)
    }

    @Test
    fun `watched marks show in a folder at once`() = runTest {
        val data = open(Mixed(folders = 1, titles = 3))
        val seen = collect(data.graph.libraryItems.folder(4, SHORTS))
        testScheduler.runCurrent()

        launch { data.graph.watchState.setWatched(2, true) }
        testScheduler.runCurrent()

        assertEquals(listOf(false, true, false), seen.first { (it.valueOrNull?.items?.any { item -> item.userState.watched }) == true }.valueOrNull!!.items.map { it.userState.watched })
    }

    @Test
    fun `pages whose list shifted between them hold nothing twice, and an empty one ends them`() {
        with(CachedLibraryItems.Companion) {
            fun page(vararg ids: Long, more: Boolean) =
                FolderPage(items = ids.map { ItemSummary(id = it, libraryId = 4, kind = ItemKind.Movie, title = "Short $it") }, more = more)
            val both = page(1, 2, 3, more = true).with(page(3, 4, more = true))
            assertEquals(listOf(1L, 2L, 3L, 4L), both.items.map { it.id })
            assertTrue(both.more)
            assertFalse(both.with(page(3, 4, more = true)).more)
        }
    }

    private companion object {
        const val SHORTS = "0/Shorts"
    }
}

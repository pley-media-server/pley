package app.pley.android.screens.library

import app.pley.android.data.LibraryItems
import app.pley.android.model.LibraryFolder
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Where a mixed library's Folders tab is, and what a folder shows. */
class LibraryFoldersTest {
    private val nature = LibraryFolder("Nature", "0/Nature")
    private val oceans = LibraryFolder("Oceans", "0/Nature/Oceans")

    private fun cells(folders: List<LibraryFolder>, titles: Int, more: Boolean = false) = FolderCells(
        folders = folders,
        titles = GridBuilder(FakeTiles).build(LibraryItems(titles, (1L..titles).map { movie(it) }), TileLook.Poster, "http://pley"),
        more = more,
    )

    @Test
    fun aFolderOpensInTheOneItIsInAndGoesUpToIt() {
        val top = FolderTrail()
        assertTrue(top.top)
        assertNull(top.key)
        assertNull("Back is the page's own at the top", top.up())

        val inside = top.into(nature).into(oceans)
        assertEquals("0/Nature/Oceans", inside.key)
        assertNull(inside.from)
        assertEquals(FolderTrail(listOf(nature), from = "0/Nature/Oceans"), inside.up())
        assertEquals(FolderTrail(from = "0/Nature"), inside.up()!!.up())
        assertNull(inside.up()!!.up()!!.up())
        // Opened again after going up, a folder starts at its own top.
        assertNull(inside.up()!!.into(oceans).from)
    }

    @Test
    fun whereTheTabIsIsSaidInTheFoldersNames() {
        assertEquals("", FolderTrail().path)
        assertEquals("Nature", FolderTrail(listOf(nature)).path)
        assertEquals("Nature / Oceans", FolderTrail(listOf(nature, oceans)).path)
        // One of the library's own folders has no name in its key.
        val films = LibraryFolder("Family films", "1")
        assertEquals("Family films", FolderTrail(listOf(films)).path)
        assertEquals("Winter", FolderTrail(listOf(films, LibraryFolder("Winter", "1/Winter"))).path)
    }

    @Test
    fun foldersComeBeforeTitles() {
        val cells = cells(listOf(nature, oceans), titles = 3)
        assertEquals(5, cells.size)
        assertEquals(listOf(nature, oceans, null, null, null, null), (0..5).map(cells::folderAt))
        assertEquals(listOf(null, null, 1L, 2L, 3L, null), (0..5).map { cells.titleAt(it)?.id })
        assertEquals(listOf(-1L, -1L, 1L, 2L, 3L, -1L), (0..5).map(cells::idAt))
        assertEquals(3, cells.positionOf(2))
        assertEquals(-1, cells.positionOf(99))
    }

    @Test
    fun goingUpLandsOnTheFolderItCameFrom() {
        val cells = cells(listOf(LibraryFolder("Collected", "0/Collected"), nature), titles = 3)
        assertEquals(1, cells.landing(FolderTrail(listOf(nature)).up()!!))
        assertEquals("a folder just opened starts at its first cell", 0, cells.landing(FolderTrail()))
        assertEquals("a folder gone meanwhile", 0, cells.landing(FolderTrail(listOf(oceans)).up()!!))
    }

    @Test
    fun theNextPageIsWantedNearTheEndOfTheOnesRead() {
        val cells = cells(listOf(nature), titles = 199, more = true)
        assertFalse(cells.wantsMore(0))
        assertFalse(cells.wantsMore(159))
        assertTrue(cells.wantsMore(160))
        assertTrue(cells.wantsMore(199))
        assertFalse("nothing follows", cells.copy(more = false).wantsMore(199))
    }
}

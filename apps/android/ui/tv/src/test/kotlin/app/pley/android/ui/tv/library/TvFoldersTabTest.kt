package app.pley.android.ui.tv.library

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.isSelected
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.test.core.app.ApplicationProvider
import app.pley.android.common.TestTags
import app.pley.android.data.Loadable
import app.pley.android.designsystem.tile.TileKind
import app.pley.android.model.FolderPage
import app.pley.android.model.ItemKind
import app.pley.android.model.ItemSummary
import app.pley.android.model.Library
import app.pley.android.model.LibraryFolder
import app.pley.android.model.LibraryKind
import app.pley.android.model.PlaylistKind
import app.pley.android.model.PlaylistSummary
import app.pley.android.testing.screens.onboarding.FakeOnboardingSource
import app.pley.android.ui.tv.onboarding.LocalOnboardingSource
import app.pley.android.ui.tv.kit.press
import app.pley.android.ui.tv.shell.RailProfile
import app.pley.android.ui.tv.shell.StartFacts
import app.pley.android.ui.tv.shell.TvApp
import app.pley.android.ui.tv.shell.TvShellSource
import app.pley.android.ui.tv.shell.TvTestApplication
import app.pley.android.ui.tv.shell.TvTestGraph
import java.io.IOException
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** A mixed library's Folders and Playlists tabs in the app's frame: where focus goes as folders open and are gone up from. */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w960dp-h540dp-land-television-xhdpi", application = TvTestApplication::class)
class TvFoldersTabTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val mixed = Library(1, "Documentaries", LibraryKind.Shows, itemCount = 40, mixed = true)

    private class Source(library: Library) : TvShellSource {
        override suspend fun startFacts() = StartFacts(server = "http://192.168.1.20:7539", signedIn = true)

        override val libraries: Flow<List<Library>> = MutableStateFlow(listOf(library))

        override val profile: Flow<RailProfile?> = MutableStateFlow(RailProfile("Anna"))

        override suspend fun keepUpdated() = Unit
    }

    private val graph get() = ApplicationProvider.getApplicationContext<TvTestApplication>().screensGraph as TvTestGraph

    private val columns = tvGridColumns(TileKind.LibraryGrid)

    private fun folder(name: String, key: String) = LibraryFolder(name, key)

    private fun titles(range: IntRange) = range.map { n ->
        ItemSummary(id = n.toLong(), libraryId = 1, kind = ItemKind.Movie, title = "Title $n", sortTitle = "Title $n")
    }

    private fun page(folders: List<LibraryFolder> = emptyList(), titles: IntRange = IntRange.EMPTY, more: Boolean = false) =
        Loadable.Ready(FolderPage(folders, titles(titles), more), fresh = true)

    private fun set(key: String?, page: Loadable<FolderPage>) {
        graph.folders.value += key to page
    }

    /** The library's page on [tab], where it was left, with focus on it. */
    private fun library(tab: String = "folders") {
        graph.left[1] = "tab=$tab"
        graph.sources.libraryList.value = Loadable.Ready(listOf(mixed), fresh = true)
        val onboarding = FakeOnboardingSource().apply { active.value = "http://s" }
        compose.setContent {
            CompositionLocalProvider(LocalOnboardingSource provides onboarding) {
                TvApp(Source(mixed), onExit = {}, reducedMotion = true)
            }
        }
        waitUntil { exists(isFocused()) }
        compose.press(Key.DirectionLeft)
        while (!exists(hasTestTag(RAIL_LIBRARY) and isFocused())) compose.press(Key.DirectionDown)
        compose.press(Key.DirectionCenter)
    }

    private fun waitUntil(condition: () -> Boolean) {
        compose.waitUntil(WITHIN_MS, condition)
        compose.waitForIdle()
    }

    private fun exists(matcher: SemanticsMatcher): Boolean = compose.onAllNodes(matcher).fetchSemanticsNodes().isNotEmpty()

    /** The focused element: a tile's name, or a button's words. */
    private fun focusedName(): String {
        val config = compose.onAllNodes(isFocused()).fetchSemanticsNodes().firstOrNull()?.config ?: return ""
        return config.getOrNull(SemanticsProperties.ContentDescription)?.joinToString()?.substringBefore(',')
            ?: config.getOrNull(SemanticsProperties.Text)?.joinToString().orEmpty()
    }

    /** One frame, with what was read by then. */
    private fun frame() {
        Thread.sleep(50)
        compose.waitForIdle()
        compose.mainClock.advanceTimeByFrame()
    }

    private fun back() {
        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
        compose.waitForIdle()
    }

    private fun nature() {
        set(null, page(listOf(folder("History", "0/History"), folder("Nature", "0/Nature")), 1..2))
        set("0/Nature", page(listOf(folder("Oceans", "0/Nature/Oceans")), 3..4))
        set("0/Nature/Oceans", page(titles = 5..6))
    }

    @Test
    fun backGoesUpToTheFolderItCameFromThenToTheRail() {
        nature()
        library()
        waitUntil { focusedName() == "History" }
        compose.press(Key.DirectionRight)
        compose.press(Key.DirectionCenter)
        waitUntil { focusedName() == "Oceans" }
        assertTrue(exists(hasText("Nature")))
        compose.press(Key.DirectionCenter)
        waitUntil { focusedName() == "Title 5" }
        assertTrue(exists(hasText("Nature / Oceans")))

        back()
        waitUntil { focusedName() == "Oceans" }
        back()
        waitUntil { focusedName() == "Nature" }
        // The library's top: Back does what it does on the other tabs.
        back()
        waitUntil { exists(hasTestTag(RAIL_LIBRARY) and isFocused()) }
        compose.press(Key.DirectionRight)
        assertEquals("Nature", focusedName())
    }

    @Test
    fun theChipOverAFolderGoesUpAsBackDoes() {
        nature()
        library()
        waitUntil { focusedName() == "History" }
        compose.press(Key.DirectionRight)
        compose.press(Key.DirectionCenter)
        waitUntil { focusedName() == "Oceans" }
        // From the last tile, not from the one under the chip.
        compose.press(Key.DirectionRight, 2)
        assertEquals("Title 4", focusedName())
        compose.press(Key.DirectionUp)
        assertEquals("Up a folder", focusedName())
        compose.press(Key.DirectionUp)
        assertTrue(exists(hasText("Folders") and isSelected() and isFocused()))
        compose.press(Key.DirectionDown)
        assertEquals("Up a folder", focusedName())
        compose.press(Key.DirectionCenter)
        waitUntil { focusedName() == "Nature" }
        assertFalse(exists(hasTestTag(TV_FOLDER_UP)))
    }

    @Test
    fun backInTheRailIsTheRails() {
        nature()
        library()
        waitUntil { focusedName() == "History" }
        compose.press(Key.DirectionCenter)
        set("0/History", page(titles = 7..7))
        waitUntil { focusedName() == "Title 7" }
        compose.press(Key.DirectionLeft)
        assertTrue(exists(hasTestTag(RAIL_LIBRARY) and isFocused()))
        back()
        assertTrue(exists(hasTestTag(TV_FOLDER_UP)))
    }

    @Test
    fun aFolderSlowToComeKeepsFocusAsItsCellsArrive() {
        set(null, page(listOf(folder("Shorts", "0/Shorts"))))
        library()
        waitUntil { focusedName() == "Shorts" }
        compose.press(Key.DirectionCenter)
        waitUntil { exists(hasTestTag(TV_FOLDER_UP)) }
        assertTrue(exists(isFocused()))
        // Focus is further along the wells than the folder has titles.
        compose.press(Key.DirectionRight, 4)
        set("0/Shorts", page(titles = 1..2))
        waitUntil { focusedName() == "Title 2" }
    }

    /** By way of another tab: the one a page opens on takes the page's first focus as well. */
    private fun fromPlaylistsToFolders(first: String) {
        library(tab = "playlists")
        waitUntil { focusedName() == "Playlists" }
        compose.press(Key.DirectionLeft, 4)
        compose.press(Key.DirectionCenter)
        waitUntil { exists(hasContentDescription(first)) }
        compose.press(Key.DirectionDown)
        assertEquals(first, focusedName())
    }

    @Test
    fun aFolderThatComesAsItsWellsAreDrawnTakesFocusWhereItBelongs() {
        nature()
        fromPlaylistsToFolders("History")
        compose.press(Key.DirectionRight)
        compose.press(Key.DirectionCenter)
        waitUntil { focusedName() == "Oceans" }
        graph.folders.value -= null as String?
        compose.mainClock.autoAdvance = false
        back()
        while (exists(hasTestTag(TV_FOLDER_UP))) frame()
        // Its wells are drawn, and focus isn't on them yet.
        nature()
        repeat(5) { frame() }
        compose.mainClock.autoAdvance = true
        waitUntil { exists(hasContentDescription("Nature")) }
        assertEquals("Nature", focusedName())
    }

    @Test
    fun aPageThatComesLeavesFocusWhereItWentSinceTheFolderWasUp() {
        nature()
        fromPlaylistsToFolders("History")
        compose.press(Key.DirectionRight)
        compose.press(Key.DirectionCenter)
        waitUntil { focusedName() == "Oceans" }
        // Up a folder from the tabs, where focus stays.
        compose.press(Key.DirectionUp, 2)
        back()
        waitUntil { exists(hasContentDescription("History")) }
        assertEquals("Folders", focusedName())
        compose.press(Key.DirectionDown)
        while (focusedName() != "History") compose.press(Key.DirectionLeft)
        set(null, page(listOf(folder("History", "0/History"), folder("Nature", "0/Nature")), 1..3))
        waitUntil { exists(hasContentDescription("Title 3", substring = true)) }
        assertEquals("History", focusedName())
    }

    @Test
    fun anEmptyFolderLeavesFocusOnTheWayUp() {
        set(null, page(listOf(folder("Empty", "0/Empty"))))
        set("0/Empty", page())
        library()
        waitUntil { focusedName() == "Empty" }
        compose.press(Key.DirectionCenter)
        waitUntil { focusedName() == "Up a folder" }
        assertTrue(exists(hasText("Nothing to play here")))
    }

    @Test
    fun aPageThatDoesntComeWaitsForRetryAndFocusGoesOnFromIt() {
        var reads = 0
        graph.nextPage = {
            reads++
            if (reads == 1) throw IOException("offline")
            set(null, page(titles = 1..columns + 1))
        }
        set(null, page(titles = 1..columns, more = true))
        library()
        waitUntil { exists(hasText("Retry")) && focusedName() == "Title 1" }
        compose.press(Key.DirectionDown)
        assertEquals("Retry", focusedName())
        compose.press(Key.DirectionCenter)
        waitUntil { focusedName() == "Title ${columns + 1}" }
        assertEquals(2, reads)
    }

    @Test
    fun aMixedLibrarysTabsAreInTheirOrderAndPlaylistsOpenFromTheirs() {
        graph.libraryPlaylists.value = Loadable.Ready(
            listOf(PlaylistSummary(id = 9, title = "Rainy Sunday", kind = PlaylistKind.Video), PlaylistSummary(id = 10, title = "Road trip", kind = PlaylistKind.Video)),
            fresh = true,
        )
        library(tab = "playlists")
        waitUntil { focusedName() == "Rainy Sunday" }
        compose.press(Key.DirectionUp)
        assertTrue(exists(hasText("Playlists") and isSelected() and isFocused()))
        val names = mutableListOf("Playlists")
        repeat(4) {
            compose.press(Key.DirectionLeft)
            names.add(0, focusedName())
        }
        assertEquals(listOf("Folders", "Recommended", "Movies and shows", "Collections", "Playlists"), names)
    }

    private companion object {
        const val WITHIN_MS = 5_000L
        const val RAIL_LIBRARY = "${TestTags.TV_RAIL}.library:1"
    }
}

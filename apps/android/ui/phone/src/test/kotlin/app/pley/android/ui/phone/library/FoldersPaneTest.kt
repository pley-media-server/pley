package app.pley.android.ui.phone.library

import android.content.Context
import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.test.core.app.ApplicationProvider
import app.pley.android.data.AppSettings
import app.pley.android.data.CollectionsRepository
import app.pley.android.data.LibrariesRepository
import app.pley.android.data.LibraryItems
import app.pley.android.data.LibraryItemsRepository
import app.pley.android.data.LibraryQuery
import app.pley.android.data.Loadable
import app.pley.android.data.Settings
import app.pley.android.designsystem.tile.rememberSkeleton
import app.pley.android.model.CollectionDetail
import app.pley.android.model.CollectionSummary
import app.pley.android.model.FolderPage
import app.pley.android.model.ItemKind
import app.pley.android.model.ItemSummary
import app.pley.android.model.Library
import app.pley.android.model.LibraryFilters
import app.pley.android.model.LibraryFolder
import app.pley.android.model.LibraryKind
import app.pley.android.screens.LibraryTab
import app.pley.android.screens.Navigator
import app.pley.android.screens.PleyKey
import app.pley.android.screens.library.LibraryDeps
import app.pley.android.screens.library.LibraryViewModel
import app.pley.android.ui.phone.shell.LocalPhoneNavigator
import app.pley.android.ui.phone.shell.LocalPhoneShell
import app.pley.android.ui.phone.shell.PhoneShellState
import app.pley.android.ui.phone.shell.TestGraph
import app.pley.android.ui.phone.shell.rememberPhoneNavigation
import app.pley.android.ui.phone.theme.PhoneTheme
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.map
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** A mixed library's Folders tab on a phone: folders open in place, and Back goes up. */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w412dp-h915dp-xxhdpi")
class FoldersPaneTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val mixed = Library(1, "Documentaries", LibraryKind.Shows, itemCount = 40, mixed = true)

    /** What the server has in each folder; null is the library's top. */
    private val folders = MutableStateFlow<Map<String?, Loadable<FolderPage>>>(emptyMap())
    private var nextPage: suspend () -> Unit = {}

    private val graph = TestGraph()
    private val deps = LibraryDeps(
        libraries = object : LibrariesRepository {
            override fun libraries(): Flow<Loadable<List<Library>>> = flowOf(Loadable.Ready(listOf(mixed), fresh = true))
            override suspend fun refresh() = Unit
            override suspend fun sort(ids: List<Long>) = Unit
            override suspend fun forgetOrder() = Unit
        },
        items = object : LibraryItemsRepository {
            override fun items(libraryId: Long, query: LibraryQuery): Flow<Loadable<LibraryItems>> = flowOf(Loadable.Loading)
            override fun filters(libraryId: Long): Flow<Loadable<LibraryFilters>> = flowOf(Loadable.Loading)
            override fun folder(libraryId: Long, folder: String?): Flow<Loadable<FolderPage>> = folders.map { it[folder] ?: Loadable.Loading }
            override suspend fun moreOfFolder(libraryId: Long, folder: String?) = nextPage()
        },
        hubs = graph.data.hubs,
        collections = object : CollectionsRepository {
            override fun collections(libraryId: Long): Flow<Loadable<List<CollectionSummary>>> = flowOf(Loadable.Loading)
            override fun collection(collectionId: Long): Flow<Loadable<CollectionDetail>> = flowOf(Loadable.Loading)
        },
        playlists = graph.data.playlists,
        settings = object : AppSettings {
            override val settings: Flow<Settings> = MutableStateFlow(Settings())
            override suspend fun update(change: (Settings) -> Settings) = Unit
        },
        origin = MutableStateFlow("http://127.0.0.1:9"),
        compute = Dispatchers.Unconfined,
    )

    private val opened = mutableListOf<PleyKey>()
    private val navigator = object : Navigator {
        override fun open(key: PleyKey) {
            opened += key
        }

        override fun back() = Unit
        override fun restart(key: PleyKey) = Unit
    }

    private fun page(vararg names: String, titles: IntRange = IntRange.EMPTY, under: String = "0", more: Boolean = false) = Loadable.Ready(
        FolderPage(
            folders = names.map { LibraryFolder(it, "$under/$it") },
            items = titles.map { ItemSummary(id = it.toLong(), libraryId = 1, kind = ItemKind.Movie, title = "Title $it", sortTitle = "Title $it") },
            more = more,
        ),
        fresh = true,
    )

    private fun show() {
        val resources = ApplicationProvider.getApplicationContext<Context>().resources
        val vm = LibraryViewModel(mixed.id, LibraryTab.Folders, null, deps, PhoneTiles { resources })
        compose.setContent {
            PhoneTheme {
                val navigation = rememberPhoneNavigation(PleyKey.Home) { }
                val words = LocalResources.current
                val shell = remember { PhoneShellState(navigation, words, null) }
                CompositionLocalProvider(LocalPhoneNavigator provides navigator, LocalPhoneShell provides shell) {
                    val state by vm.state.collectAsStateWithLifecycle()
                    FoldersPane(state, vm, rememberSkeleton(animated = false))
                }
            }
        }
        compose.waitForIdle()
    }

    private fun tap(name: String) {
        compose.onNodeWithText(name).performClick()
        compose.waitForIdle()
    }

    private fun backGoesUp(): Boolean = compose.runOnUiThread { compose.activity.onBackPressedDispatcher.hasEnabledCallbacks() }

    private fun back() {
        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
        compose.waitForIdle()
    }

    private val grid get() = compose.onNodeWithTag(FOLDERS_GRID)

    @Test
    fun foldersOpenInPlaceAndBackGoesUpOneAtATime() {
        folders.value = mapOf(
            null to page("History", "Nature", titles = 1..1),
            "0/Nature" to page("Oceans", titles = 2..2, under = "0/Nature"),
            "0/Nature/Oceans" to page(titles = 3..3),
        )
        show()
        compose.onNodeWithTag(FOLDER_UP).assertDoesNotExist()
        assertFalse(backGoesUp())

        tap("Nature")
        tap("Oceans")
        compose.onNodeWithText("Nature / Oceans").assertExists()
        compose.onNodeWithContentDescription("Title 3", substring = true).performClick()
        assertEquals(listOf<PleyKey>(PleyKey.Item(3)), opened)

        assertTrue(backGoesUp())
        back()
        compose.onNodeWithText("Oceans").assertExists()
        compose.onNodeWithTag(FOLDER_UP).performClick()
        compose.waitForIdle()
        compose.onNodeWithText("History").assertExists()
        compose.onNodeWithTag(FOLDER_UP).assertDoesNotExist()
        // At the library's top, Back leaves the page as on the other tabs.
        assertFalse(backGoesUp())
    }

    @Test
    fun goingUpFindsTheFolderWhereItWasLeft() {
        folders.value = mapOf(null to page(*Array(80) { "Folder ${it + 1}" }), "0/Folder 60" to page(titles = 1..1))
        show()
        grid.performScrollToNode(hasText("Folder 60"))
        val top = compose.onNodeWithText("Folder 60").fetchSemanticsNode().boundsInRoot.top
        tap("Folder 60")
        compose.onNodeWithContentDescription("Title 1", substring = true).assertExists()
        back()
        assertEquals(top, compose.onNodeWithText("Folder 60").fetchSemanticsNode().boundsInRoot.top, 1f)
    }

    @Test
    fun theNextPageComesWithTheEndAndAFailedOneWaitsForRetry() {
        var reads = 0
        nextPage = {
            reads++
            if (reads == 1) throw IOException("offline")
            folders.value = mapOf(null to page(titles = 1..5))
        }
        folders.value = mapOf(null to page(titles = 1..3, more = true))
        show()
        compose.waitUntil(5_000) { reads == 1 }
        grid.performScrollToNode(hasText("Retry"))
        tap("Retry")
        assertEquals(2, reads)
        grid.performScrollToNode(hasContentDescription("Title 5", substring = true))
        compose.onNodeWithText("Retry").assertDoesNotExist()
    }

    @Test
    fun theLastCellOnScreenIsTheLastFolderOfItsRow() {
        // 200 folders two in a row, then titles.
        assertEquals(1, lastCell(0, folders = 200, columns = 2))
        assertEquals(131, lastCell(65, folders = 200, columns = 2))
        assertEquals(199, lastCell(99, folders = 200, columns = 2))
        assertEquals("the first title", 200, lastCell(100, folders = 200, columns = 2))
        assertEquals(210, lastCell(110, folders = 200, columns = 2))
        // A last row that isn't full.
        assertEquals(listOf(4, 6, 7), listOf(0, 1, 2).map { lastCell(it, folders = 7, columns = 5) })
        assertEquals("titles alone", 12, lastCell(12, folders = 0, columns = 5))
    }

    @Test
    fun manyFoldersAreReadAPageAtATime() {
        var pages = 1
        fun read() = page(*Array(pages * 200) { "Folder ${it + 1}" }, more = pages < 10)
        nextPage = {
            pages++
            folders.value = mapOf(null to read())
        }
        folders.value = mapOf(null to read())
        show()
        assertEquals("as it opens", 1, pages)
        for ((folder, read) in listOf("Folder 120" to 1, "Folder 180" to 2, "Folder 300" to 2, "Folder 380" to 3)) {
            grid.performScrollToNode(hasText(folder))
            compose.waitForIdle()
            assertEquals("pages read at $folder", read, pages)
        }
    }

    @Test
    fun aFolderThatCantBeReadSaysSoAndAnEmptyOneToo() {
        folders.value = mapOf(null to page("Drafts", "Offline"), "0/Drafts" to page(), "0/Offline" to Loadable.Failed(IOException("offline")))
        show()
        tap("Offline")
        compose.onNodeWithText("Retry").assertExists()
        back()
        tap("Drafts")
        compose.onNodeWithText("Nothing to play here").assertExists()
        // The way up stays over both.
        compose.onNodeWithTag(FOLDER_UP).assertExists()
    }
}

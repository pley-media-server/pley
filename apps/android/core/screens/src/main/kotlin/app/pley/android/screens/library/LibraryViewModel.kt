@file:OptIn(ExperimentalCoroutinesApi::class)

package app.pley.android.screens.library

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.pley.android.data.AppSettings
import app.pley.android.data.CollectionsRepository
import app.pley.android.data.GridDensity
import app.pley.android.data.HubsRepository
import app.pley.android.data.LibrariesRepository
import app.pley.android.data.LibraryItems
import app.pley.android.data.LibraryItemsRepository
import app.pley.android.data.LibraryViews
import app.pley.android.data.Loadable
import app.pley.android.data.PlaylistsRepository
import app.pley.android.data.map
import app.pley.android.data.valueOrNull
import app.pley.android.model.CategoryRef
import app.pley.android.model.CollectionCategory
import app.pley.android.model.DynamicRangeFilter
import app.pley.android.model.FolderPage
import app.pley.android.model.Hub
import app.pley.android.model.ItemKind
import app.pley.android.model.ItemSummary
import app.pley.android.model.Library
import app.pley.android.model.LibraryCategory
import app.pley.android.model.LibraryFilters
import app.pley.android.model.LibraryFolder
import app.pley.android.model.LibraryKind
import app.pley.android.model.LibrarySort
import app.pley.android.model.ResolutionFilter
import app.pley.android.model.SortOrder
import app.pley.android.screens.LibraryTab
import app.pley.android.screens.PleyKey
import app.pley.android.screens.ScreensGraph
import app.pley.android.screens.collection.CategoryChoice
import app.pley.android.screens.collection.CollectionsView
import app.pley.android.screens.collection.tile
import app.pley.android.screens.home.collectionOf
import app.pley.android.screens.home.pageOf
import app.pley.android.screens.home.seeAllView
import app.pley.android.screens.playlists.PlaylistCard
import app.pley.android.screens.playlists.cards
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.mapLatest
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.flow.onStart
import kotlinx.coroutines.flow.scan
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/** What a library page reads, and from where. */
class LibraryDeps(
    val libraries: LibrariesRepository,
    val items: LibraryItemsRepository,
    val hubs: HubsRepository,
    val collections: CollectionsRepository,
    val playlists: PlaylistsRepository,
    val settings: AppSettings,
    /** The server in use (its origin), for the pictures. */
    val origin: Flow<String?>,
    /** Where tiles and the A to Z are worked out. */
    val compute: CoroutineDispatcher = Dispatchers.Default,
    /** How each library was left, to open it so again. */
    val views: LibraryViews = LibraryViews.None,
) {
    companion object {
        fun of(graph: ScreensGraph): LibraryDeps = LibraryDeps(
            libraries = graph.data.libraries,
            items = graph.data.libraryItems,
            hubs = graph.data.hubs,
            collections = graph.data.collections,
            playlists = graph.data.playlists,
            settings = graph.data.settings,
            origin = graph.data.servers.active,
            views = graph.data.libraryViews,
        )
    }
}

/**
 * A row of tiles: one of the library's hubs. [opens] says where each tile
 * goes, by position.
 */
data class TileRow<T : Any>(
    val key: String,
    val title: String,
    val look: TileLook,
    val tiles: List<T>,
    val opens: List<PleyKey>,
    /** The collection the row shows, which its title and See all open; `null` for Continue Watching. */
    val collection: PleyKey? = null,
    /**
     * The Library tab's sort its See all shows ([LibraryViewModel.seeAll])
     * when the server names no collection (one older than collections'
     * rows); `null` without one.
     */
    val seeAll: String? = null,
)

/**
 * A collection's tile, with its count for the badge on its poster, and
 * the category the Collections tab groups it by.
 */
data class CollectionTile<T : Any>(
    val id: Long,
    val count: Int,
    val tile: T,
    val category: CategoryRef? = null,
)

/** The Library tab's grid: its cells, the A to Z when it has one, how its tiles look. */
data class LibraryGrid<T : Any>(
    val cells: Loadable<GridCells<T>>,
    val look: TileLook,
    /** Sorted by title, every item loaded, more than 30 of them. */
    val index: AlphaIndex?,
)

/**
 * A library page (design spec §4.2): its name, the tabs, and each tab's
 * content. [library] is `null` until known; [missing] when the server has
 * no such library for this profile.
 */
data class LibraryUiState<T : Any>(
    val libraryId: Long,
    val library: Library? = null,
    val missing: Boolean = false,
    /** Why the library couldn't be read, while nothing saved shows. */
    val libraryError: Throwable? = null,
    val params: LibraryParams = LibraryParams(),
    /**
     * The tab the page opened on: `null` while the one the library was left
     * on is read, when the page shows no tab yet.
     */
    val openedOn: LibraryTab? = null,
    val tabs: List<LibraryTab> = LibraryParams.tabsAround(params.tab),
    val sorts: List<LibrarySort> = LibraryParams.sortsFor(LibraryKind.Movies),
    /** Genres, years, resolutions and dynamic ranges the listing can be filtered by (none for music). */
    val filters: LibraryFilters = LibraryFilters(),
    val grid: LibraryGrid<T> = LibraryGrid(Loadable.Loading, TileLook.Poster, null),
    val density: GridDensity = GridDensity.Medium,
    /** The Recommended tab's rows: the library's hubs. */
    val recommended: Loadable<List<TileRow<T>>> = Loadable.Loading,
    /** The Collections tab: the collections by category, as filtered. */
    val collections: Loadable<CollectionsView<T>> = Loadable.Loading,
    /** The Folders tab: a mixed library as it lies in its folders. */
    val folders: FoldersView<T> = FoldersView(),
    /** The Playlists tab: the playlists with something from a mixed library. */
    val playlists: Loadable<List<PlaylistCard>> = Loadable.Loading,
) {
    val category: LibraryCategory? get() = library?.category

    /** Back goes up a folder ([LibraryViewModel.folderUp]): the Folders tab shows, with a folder open. */
    val backGoesUp: Boolean get() = params.tab == LibraryTab.Folders && !folders.trail.top

    /** The listing is narrowed by a filter. */
    val filtered: Boolean get() = params.filtered

    /**
     * The resolutions to choose from: the library's (none for music), and
     * the one chosen while it has it no more, so it can be seen and changed.
     */
    val resolutions: List<ResolutionFilter> get() = offered(filters.resolutionChoices, params.resolution)

    /** The dynamic ranges to choose from, as [resolutions]. */
    val dynamicRanges: List<DynamicRangeFilter> get() = offered(filters.dynamicRangeChoices, params.dynamicRange)

    private fun <C> offered(choices: List<C>, chosen: C?): List<C> = if (chosen == null || chosen in choices) choices else choices + chosen

    /** Where a tile of the grid goes: an artist's page in music, a book's in audiobooks, else the item's. */
    fun opens(itemId: Long): PleyKey = when (category) {
        LibraryCategory.Music -> PleyKey.Artist(itemId)
        LibraryCategory.Audiobooks -> PleyKey.Book(itemId)
        else -> PleyKey.Item(itemId)
    }
}

/**
 * One library's page, shared by phones and TVs (apps/web/src/pages/LibraryPage.tsx):
 *
 * - **Recommended:** the library's hubs, the rows administrators chose.
 * - **Library:** every item, in a grid sized from the listing's total;
 *   sorted, ordered and filtered by watched state, genre, year, resolution
 *   and dynamic range as the web does, with the A to Z when sorted by
 *   title. Sorted by bitrate, tiles say what the files are like; filtered
 *   by resolution or dynamic range, they carry their quality badges.
 * - **Collections:** the library's collections (not for music), by
 *   category, filtered by type and category ([CollectionsView]).
 * - **Folders** and **Playlists,** a mixed library's alone: its titles as
 *   they lie in its folders, read a page at a time ([FolderTrail] is where
 *   the tab is, for as long as the page is open), and the playlists with
 *   something from it.
 *
 * [params] are the tab, sort and filters, which the screen keeps across
 * process death ([LibraryParams.toQueryString] of [LibraryUiState.params]),
 * handing them back as [saved]; a page opened anew starts with the sort
 * and filters the library was left in on this device ([LibraryViews]),
 * read before the page shows anything, on [tab], or without one on the
 * tab it was left on ([first] the first time: Library, as the web, unless
 * the screen says otherwise). Opened with a [view] (a
 * row's See all), it starts in that instead, as the web's address with a
 * sort does. Each tab reads only once it has been shown. Tiles and the A
 * to Z are worked out off the main thread.
 */
class LibraryViewModel<T : Any>(
    val libraryId: Long,
    tab: LibraryTab?,
    saved: String?,
    private val deps: LibraryDeps,
    private val tiles: TileFactory<T>,
    view: String? = null,
    private val first: LibraryTab = LibraryTab.Library,
) : ViewModel() {
    private val opening = tab ?: first

    // A view written down names its tab unless it is Library, whatever a library first opens on.
    private val params = MutableStateFlow((saved ?: view)?.let { LibraryParams.parse(it, tab ?: LibraryTab.Library) } ?: LibraryParams(tab = opening))

    /** The view the library was left in is read (a page that came back has its own, as does one opened with a view). */
    private val viewRead = MutableStateFlow(saved != null || view != null)

    /** The tab the page opened on, once the view it was left in is read. */
    private val openedOn = MutableStateFlow(if (viewRead.value) params.value.tab else null)
    private val retry = MutableStateFlow(0)
    private val builder = GridBuilder(tiles)

    private val libraryLoad: Flow<Loadable<Library?>> = retry.flatMapLatest {
        deps.libraries.libraries().map { loadable -> loadable.map { list -> list.firstOrNull { it.id == libraryId } } }
    }

    private val library: Flow<Library?> = libraryLoad.map { it.valueOrNull }.distinctUntilChanged()

    private val category: Flow<LibraryCategory> = library.filterNotNull().map { it.category }.distinctUntilChanged()

    private val origin: Flow<String> = deps.origin.map { it.orEmpty() }.distinctUntilChanged()

    /** The params such a library can show, once it is known and the view it was left in read. */
    private val shown: Flow<LibraryParams> = flow {
        viewRead.first { it }
        emitAll(combine(params, library) { p, lib -> lib?.let { p.validFor(it, first) } ?: p })
    }.distinctUntilChanged()

    /** Tabs shown so far: each reads from the first time it shows, and keeps reading after. */
    private val visited: Flow<Set<LibraryTab>> = shown.map { it.tab }.scan(emptySet<LibraryTab>()) { seen, tab -> seen + tab }

    private fun opened(tab: LibraryTab): Flow<Boolean> = visited.map { tab in it }.distinctUntilChanged()

    private val grid: Flow<LibraryGrid<T>> = opened(LibraryTab.Library).flatMapLatest { open ->
        if (!open) return@flatMapLatest flowOf(LibraryGrid<T>(Loadable.Loading, TileLook.Poster, null))
        combine(category, shown, origin, retry) { category, p, origin, _ -> GridKey(category, p, origin) }
            .distinctUntilChanged()
            .flatMapLatest { key ->
                deps.items.items(libraryId, key.params.query())
                    .mapLatest { loadable -> grid(loadable, key) }
                    .onStart { emit(LibraryGrid(Loadable.Loading, key.look, null)) }
            }
            .onStart { emit(LibraryGrid(Loadable.Loading, TileLook.Poster, null)) }
    }.flowOn(deps.compute)

    private val filters: Flow<LibraryFilters> = opened(LibraryTab.Library).flatMapLatest { open ->
        if (!open) return@flatMapLatest flowOf(LibraryFilters())
        category.flatMapLatest { category ->
            if (category.audio) flowOf(LibraryFilters()) else deps.items.filters(libraryId).map { it.valueOrNull ?: LibraryFilters() }
        }.onStart { emit(LibraryFilters()) }
    }.distinctUntilChanged()

    private val chosenCategory = MutableStateFlow<CategoryChoice>(CategoryChoice.All)

    private val collectionTiles: Flow<Loadable<List<CollectionTile<T>>>> = combine(library, origin) { lib, o -> lib to o }
        .flatMapLatest { (lib, origin) ->
            if (lib == null || lib.category.audio) return@flatMapLatest flowOf(Loadable.Ready(emptyList(), fresh = true))
            deps.collections.collections(libraryId).map { loadable ->
                loadable.map { list -> list.map { it.tile(tiles.collection(it, lib.category, origin)) } }
            }
        }

    // The tab waits for the categories, or their failure: groups arriving after
    // the collections would go in above them, and the grid would keep its place
    // on the first collection, opening part way down. Without them (failed),
    // every collection shows, under its own category in the order they come.
    private val categories: Flow<List<CollectionCategory>> = deps.collections.categories()
        .filter { it !is Loadable.Loading }
        .map { it.valueOrNull.orEmpty() }
        .distinctUntilChanged()

    private val collections: Flow<Loadable<CollectionsView<T>>> = opened(LibraryTab.Collections).flatMapLatest { open ->
        if (!open) return@flatMapLatest flowOf(Loadable.Loading)
        combine(collectionTiles, categories, chosenCategory) { tiles, categories, chosen ->
            tiles.map { CollectionsView.of(it, categories, chosen) }
        }
    }.flowOn(deps.compute)

    private val recommended: Flow<Loadable<List<TileRow<T>>>> = opened(LibraryTab.Recommended).flatMapLatest { open ->
        if (!open) return@flatMapLatest flowOf(Loadable.Loading)
        combine(category, origin) { c, o -> c to o }.flatMapLatest { (category, origin) ->
            deps.hubs.library(libraryId).map { hubs ->
                hubs.map { value -> value.hubs.filter { it.items.isNotEmpty() }.map { row(it, category, origin) } }
            }
        }.onStart { emit(Loadable.Loading) }
    }.flowOn(deps.compute)

    private val trail = MutableStateFlow(FolderTrail())
    private val moreFailed = MutableStateFlow(false)
    private var readingMore: Job? = null
    private val folderBuilder = GridBuilder(tiles)

    /** The Folders tab as it last was: a page come back to after a while starts from it, not from the library's top. */
    @Volatile private var lastFolders = FoldersView<T>()

    // Asked for only once the library says it is mixed: any other has neither, and refuses its folders.
    private val mixed: Flow<Boolean> = category.map { it == LibraryCategory.Mixed }.distinctUntilChanged()

    private val folders: Flow<FoldersView<T>> = combine(opened(LibraryTab.Folders), mixed) { open, mixed -> open && mixed }.flatMapLatest { shown ->
        if (!shown) return@flatMapLatest flowOf(lastFolders)
        combine(trail, origin, retry) { trail, origin, retry -> Triple(trail, origin, retry) }.flatMapLatest { (trail, origin) ->
            val cells = deps.items.folder(libraryId, trail.key).mapLatest { page -> page.map { cells(it, origin) } }
            combine(cells, moreFailed) { shown, failed -> FoldersView(trail, shown, failed) }
        }
    }.onStart { emit(lastFolders) }.onEach { lastFolders = it }.flowOn(deps.compute)

    private val playlists: Flow<Loadable<List<PlaylistCard>>> = combine(opened(LibraryTab.Playlists), mixed) { open, mixed -> open && mixed }
        .flatMapLatest { shown ->
            if (shown) retry.flatMapLatest { deps.playlists.playlistsWith(libraryId).cards(deps.origin) } else flowOf(Loadable.Loading)
        }
        .onStart { emit(Loadable.Loading) }
        .flowOn(deps.compute)

    private val density: Flow<GridDensity> = deps.settings.settings.map { it.gridDensity }.distinctUntilChanged()

    val state: StateFlow<LibraryUiState<T>> = combine(
        combine(libraryLoad, shown) { load, p -> load to p },
        grid,
        filters,
        density,
        combine(recommended, collections, folders, playlists, ::OtherTabs),
    ) { (load, p), grid, filters, density, others ->
        val lib = load.valueOrNull
        val tabs = lib?.let { LibraryParams.tabsFor(it.category) } ?: LibraryParams.tabsAround(p.tab)
        LibraryUiState(
            libraryId = libraryId,
            library = lib,
            missing = load is Loadable.Ready && lib == null,
            libraryError = (load as? Loadable.Failed)?.takeIf { lib == null }?.error,
            params = p,
            // A tab the library doesn't have (any more) isn't the one the page opened on.
            openedOn = openedOn.value?.takeIf { it in tabs } ?: p.tab,
            tabs = tabs,
            sorts = LibraryParams.sortsFor(lib?.kind ?: LibraryKind.Movies),
            filters = filters,
            grid = grid,
            density = density,
            recommended = others.recommended,
            collections = others.collections,
            folders = others.folders,
            playlists = others.playlists,
        )
    }.stateIn(viewModelScope, SharingStarted.WhileSubscribed(STOP_AFTER_MS), LibraryUiState(libraryId, params = params.value, openedOn = openedOn.value))

    init {
        viewModelScope.launch {
            if (!viewRead.value) {
                // A slow disk doesn't hold the page up for long: it opens as it is.
                val left = withTimeoutOrNull(VIEW_READ_MS) { deps.views.of(libraryId) }
                // Unless something was chosen meanwhile. A page opened on a tab stays on it.
                if (!left.isNullOrEmpty()) {
                    val view = LibraryParams.parse(left)
                    params.compareAndSet(LibraryParams(tab = opening), if (tab != null) view.copy(tab = tab) else view)
                }
                openedOn.value = params.value.tab
                viewRead.value = true
            }
            // What is chosen from now on is how the library opens next time.
            params.map(::kept).distinctUntilChanged().drop(1).collect { deps.views.keep(libraryId, it) }
        }
    }

    /**
     * [params] as kept for next time: nothing ("") for the view a library
     * first opens in, which needs no remembering. The Library tab as it
     * comes is written out where that isn't it, since an empty view is
     * forgotten.
     */
    private fun kept(params: LibraryParams): String = when (params) {
        LibraryParams(tab = first) -> ""
        else -> params.view().ifEmpty { "tab=${LibraryTab.Library.wire}" }
    }

    /** Shows [tab]; its content starts reading the first time. */
    fun select(tab: LibraryTab) = params.update { it.copy(tab = tab) }

    /** A Recommended row's See all ([TileRow.seeAll]): the Library tab in that sort, without filters, as the web's link to it. */
    fun seeAll(view: String) {
        params.value = LibraryParams.parse(view, LibraryTab.Library)
    }

    /**
     * Opens [folder], one of those the Folders tab shows: not a second time
     * when it is pressed again before what is in it shows.
     */
    fun openFolder(folder: LibraryFolder) {
        val shown = state.value.folders
        if (shown.trail == trail.value && shown.cells.valueOrNull?.folders?.contains(folder) == true) go(shown.trail.into(folder))
    }

    /** Up a folder; `false` at the library's top, where Back does what it does on the other tabs. */
    fun folderUp(): Boolean {
        go(trail.value.up() ?: return false)
        return true
    }

    private fun go(to: FolderTrail) {
        readingMore?.cancel()
        moreFailed.value = false
        trail.value = to
    }

    /** The Folders tab shows cells as far as [position]: the next page is read as its end comes near. Cheap; call it as the tab scrolls. */
    fun showingFolder(position: Int) {
        val shown = state.value.folders
        // The state follows a moment later: a page that has just failed, or a folder just opened, isn't in it yet.
        if (moreFailed.value || shown.trail != trail.value) return
        if (shown.cells.valueOrNull?.wantsMore(position) == true) moreOfFolder()
    }

    /** Reads the next page of the folder shown: again, after one that didn't come. */
    fun moreOfFolder() {
        if (readingMore?.isActive == true) return
        moreFailed.value = false
        val at = trail.value.key
        readingMore = viewModelScope.launch {
            try {
                deps.items.moreOfFolder(libraryId, at)
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                moreFailed.value = true
            }
        }
    }

    /** Shows the Collections tab's collections of one category, or of every one. */
    fun collectionCategory(category: CategoryChoice) {
        chosenCategory.value = category
    }

    /** Shows every collection again. */
    fun clearCollectionFilters() {
        chosenCategory.value = CategoryChoice.All
    }

    /** Sorts by [sort] in its own order (titles A to Z, the rest newest or best first). */
    fun sortBy(sort: LibrarySort) = params.update { if (it.sort == sort) it else it.sortedBy(sort) }

    fun order(order: SortOrder) = params.update { it.copy(order = order) }

    fun flipOrder() = params.update { it.flipped() }

    /** `false` unwatched only, `true` watched only, `null` both. */
    fun watched(watched: Boolean?) = params.update { it.copy(watched = watched) }

    fun genre(genre: String?) = params.update { it.copy(genre = genre) }

    fun year(year: Int?) = params.update { it.copy(year = year) }

    fun resolution(resolution: ResolutionFilter?) = params.update { it.copy(resolution = resolution) }

    fun dynamicRange(dynamicRange: DynamicRangeFilter?) = params.update { it.copy(dynamicRange = dynamicRange) }

    fun clearFilters() = params.update { it.cleared() }

    /** Cards smaller or larger, for every grid on this device. */
    fun density(density: GridDensity) {
        viewModelScope.launch { deps.settings.update { it.copy(gridDensity = density) } }
    }

    /** Reads what failed again. */
    fun retry() {
        retry.update { it + 1 }
        viewModelScope.launch { runCatching { deps.libraries.refresh() } }
    }

    /** The grid shows [position] now: a big library's window follows it. Cheap; call it as the grid scrolls. */
    fun showing(position: Int) {
        val p = state.value.params
        deps.items.showing(libraryId, p.query(), position)
    }

    /** "Save as…": the smart playlist sheet, with the listing's filters in Plex's syntax. */
    fun saveAs(): PleyKey = PleyKey.SaveSmartPlaylist(libraryId, SmartFilter.of(state.value.params))

    private fun grid(loadable: Loadable<LibraryItems>, key: GridKey): LibraryGrid<T> {
        val cells = loadable.map { builder.build(it, key.look, key.origin) }
        val items = loadable.valueOrNull
        val index = if (key.params.sort == LibrarySort.Title && items != null && items.complete && items.total > AlphaIndex.MIN_ITEMS) {
            AlphaIndex.of(items.items)
        } else {
            null
        }
        return LibraryGrid(cells, key.look, index)
    }

    private fun cells(page: FolderPage, origin: String): FolderCells<T> = FolderCells(
        folders = page.folders,
        titles = folderBuilder.build(LibraryItems(page.items.size, page.items), TileLook.Poster, origin),
        more = page.more,
    )

    private fun row(hub: Hub, category: LibraryCategory, origin: String): TileRow<T> {
        val look = when {
            hub.key.startsWith("continue_watching") -> TileLook.Landscape
            category.audio -> TileLook.Square
            else -> TileLook.Poster
        }
        return TileRow(
            key = hub.key,
            title = hub.title,
            look = look,
            tiles = hub.items.map { tiles.item(it, look, origin) },
            opens = hub.items.map { opens(it) },
            collection = collectionOf(hub),
            seeAll = seeAllView(hub.key),
        )
    }

    /** What the tabs but Library show. */
    private data class OtherTabs<T : Any>(
        val recommended: Loadable<List<TileRow<T>>>,
        val collections: Loadable<CollectionsView<T>>,
        val folders: FoldersView<T>,
        val playlists: Loadable<List<PlaylistCard>>,
    )

    private data class GridKey(val category: LibraryCategory, val params: LibraryParams, val origin: String) {
        val look: TileLook
            get() = when {
                category.audio -> TileLook.Square
                params.sort == LibrarySort.Bitrate -> TileLook.Bitrate
                params.badges -> TileLook.Badged
                else -> TileLook.Poster
            }
    }

    companion object {
        /** How long a page's reads outlive it being on screen (a rotation, a quick look elsewhere). */
        const val STOP_AFTER_MS = 5_000L

        /** How long a page waits for the view its library was left in. */
        const val VIEW_READ_MS = 500L

        /** Where opening [item] goes: artists, albums and books have pages of their own. */
        fun opens(item: ItemSummary): PleyKey = pageOf(item)
    }
}

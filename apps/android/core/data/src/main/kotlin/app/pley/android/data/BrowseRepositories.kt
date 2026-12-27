package app.pley.android.data

import app.pley.android.model.CollectionCategory
import app.pley.android.model.CollectionDetail
import app.pley.android.model.CollectionSummary
import app.pley.android.model.DynamicRangeFilter
import app.pley.android.model.FolderPage
import app.pley.android.model.HistoryPage
import app.pley.android.model.Hubs
import app.pley.android.model.ItemDetail
import app.pley.android.model.ItemSummary
import app.pley.android.model.Library
import app.pley.android.model.LibraryFilters
import app.pley.android.model.LibrarySort
import app.pley.android.model.MergedCollection
import app.pley.android.model.PersonDetail
import app.pley.android.model.ResolutionFilter
import app.pley.android.model.SearchResults
import app.pley.android.model.SortOrder
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flowOf

/** The libraries this profile may see, in the server's order (the profile's own, once it chose one). */
interface LibrariesRepository {
    fun libraries(): Flow<Loadable<List<Library>>>

    suspend fun refresh()

    /**
     * Lists the libraries in the order of [ids], every one of them once,
     * for this profile alone: on every list of them, on every device.
     * Throws when the server refuses (`409`: libraries came or went).
     */
    suspend fun sort(ids: List<Long>)

    /** Lists the libraries in the order everyone sees again. */
    suspend fun forgetOrder()
}

/** The rows of Home, and of each library's Recommended tab. */
interface HubsRepository {
    fun home(): Flow<Loadable<Hubs>>

    fun library(libraryId: Long): Flow<Loadable<Hubs>>

    suspend fun refresh()
}

/** How a library is listed: the web's sorts and filters. */
data class LibraryQuery(
    val sort: LibrarySort = LibrarySort.Title,
    val order: SortOrder = SortOrder.Ascending,
    /** `true` unwatched only, `false` watched only, `null` both. */
    val unwatched: Boolean? = null,
    val genre: String? = null,
    val year: Int? = null,
    val resolution: ResolutionFilter? = null,
    val dynamicRange: DynamicRangeFilter? = null,
)

/**
 * A library's items as one list, however many there are: the first ones
 * for the first frame, the rest in pages after.
 *
 * A big library (above 5,000 items, 2,000 on the smallest TVs) is held as
 * a window of 2,000 items around what is on screen: [items] then starts
 * at position [offset] of the listing, and [get] is `null` outside it
 * until the window moves there ([LibraryItemsRepository.showing]).
 */
data class LibraryItems(
    val total: Int,
    /** What is loaded so far, in order. */
    val items: List<ItemSummary>,
    /** The position of `items[0]` in the whole listing: 0 unless [windowed]. */
    val offset: Int = 0,
    /** Only a window of the listing is held; the grid says where it is with [LibraryItemsRepository.showing]. */
    val windowed: Boolean = false,
) {
    /** The item at [position] of the whole listing; `null` while it isn't loaded. */
    operator fun get(position: Int): ItemSummary? = items.getOrNull(position - offset)

    /** Every item is loaded (never true of a windowed listing). */
    val complete: Boolean get() = !windowed && items.size >= total
}

interface LibraryItemsRepository {
    fun items(libraryId: Long, query: LibraryQuery): Flow<Loadable<LibraryItems>>

    fun filters(libraryId: Long): Flow<Loadable<LibraryFilters>>

    /**
     * The grid of [libraryId] listed by [query] shows [position] now: a
     * windowed listing moves its window there. Cheap: call it as the grid
     * scrolls.
     */
    fun showing(libraryId: Long, query: LibraryQuery, position: Int) {}

    /**
     * A folder of a mixed library ([folder], the server's key of it;
     * `null` is the library's top), as far as it is read: its folders, then
     * its titles. Read again, it comes with as many as were shown.
     */
    fun folder(libraryId: Long, folder: String?): Flow<Loadable<FolderPage>>

    /** Reads the page after what [folder] shows, if there is one. Throws when the server can't answer. */
    suspend fun moreOfFolder(libraryId: Long, folder: String?)
}

/** An item's page: its details, children, next episode, related items and collections. */
interface ItemRepository {
    fun detail(itemId: Long): Flow<Loadable<ItemDetail>>

    /** A show's seasons, a season's episodes, an album's tracks. */
    fun children(itemId: Long): Flow<Loadable<List<ItemSummary>>>

    /** The episode to play next for a show or season. */
    fun onDeck(itemId: Long): Flow<Loadable<ItemSummary?>>

    fun related(itemId: Long): Flow<Loadable<List<ItemSummary>>>

    fun collectionsOf(itemId: Long): Flow<Loadable<List<CollectionSummary>>>

    /** The episode after [itemId], asked fresh (Up Next). */
    suspend fun next(itemId: Long): ItemSummary?

    /** Loads [itemId]'s details ahead (a likely next tap), at low priority. */
    fun prefetch(itemId: Long)

    /** Asks for [itemId]'s children ahead, unless they are kept already (a season's episodes, before it is shown). */
    suspend fun warmChildren(itemId: Long) {}

    /**
     * [itemId]'s details as held in memory now, without asking for them:
     * a page seen before, or one asked for ahead. A page that finds them
     * draws itself at once, with no outline first.
     */
    fun held(itemId: Long): ItemDetail? = null

    /** [itemId]'s children as held in memory now. */
    fun heldChildren(itemId: Long): List<ItemSummary>? = null

    /** The episode [itemId] plays next as held in memory now; `null` when that isn't held. */
    fun heldOnDeck(itemId: Long): Loadable<ItemSummary?>? = null
}

interface SearchRepository {
    /** Results for [query]: only the latest query's answer is kept. */
    fun search(query: String): Flow<Loadable<SearchResults>>

    /** This profile's recent searches, newest first (10 at most). */
    val recent: Flow<List<String>>

    /** Keeps [query] among the recent searches: searched on purpose (submitted, or a result opened). */
    suspend fun remember(query: String) {}

    /** Forgets this profile's recent searches. */
    suspend fun clearRecent() {}
}

interface PeopleRepository {
    fun person(personId: Long): Flow<Loadable<PersonDetail>>
}

interface CollectionsRepository {
    fun collections(libraryId: Long): Flow<Loadable<List<CollectionSummary>>>

    fun collection(collectionId: Long): Flow<Loadable<CollectionDetail>>

    /** The categories collections are grouped by, in order. */
    fun categories(): Flow<Loadable<List<CollectionCategory>>> = flowOf(Loadable.Ready(emptyList(), fresh = true))

    /** A Home row of several collections of one title ([collectionIds], in the row's order): every title in them. */
    fun merged(collectionIds: List<Long>): Flow<Loadable<MergedCollection>> = flowOf(Loadable.Loading)
}

/** What this profile watched, newest first; entries can be removed. */
interface HistoryRepository {
    fun history(): Flow<Loadable<HistoryPage>>

    suspend fun loadMore()

    suspend fun remove(entryId: Long)
}

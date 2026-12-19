package app.pley.android.screens.library

import app.pley.android.data.LibraryQuery
import app.pley.android.model.DynamicRangeFilter
import app.pley.android.model.ItemKind
import app.pley.android.model.LibraryKind
import app.pley.android.model.LibrarySort
import app.pley.android.model.ResolutionFilter
import app.pley.android.model.SortOrder
import app.pley.android.screens.LibraryTab
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The library page's address, as the web's LibraryPage reads and writes it, and the listing it asks for. */
class LibraryParamsTest {
    @Test
    fun aFreshPageIsTheLibraryTabByTitle() {
        val params = LibraryParams.parse("")
        assertEquals(LibraryParams(), params)
        assertEquals("", params.toQueryString())
        assertEquals(LibraryQuery(LibrarySort.Title, SortOrder.Ascending), params.query())
    }

    @Test
    fun theQueryRoundTrips() {
        val params = LibraryParams(
            tab = LibraryTab.Library,
            sort = LibrarySort.Year,
            order = SortOrder.Ascending,
            watched = false,
            genre = "Science Fiction",
            year = 1999,
        )
        val query = params.toQueryString()
        assertEquals("sort=year&order=asc&watched=false&genre=Science+Fiction&year=1999", query)
        assertEquals(params, LibraryParams.parse(query))
    }

    @Test
    fun resolutionAndDynamicRangeRoundTripAfterTheYear() {
        val params = LibraryParams(year = 2016, resolution = ResolutionFilter.Uhd, dynamicRange = DynamicRangeFilter.DolbyVision)
        val query = params.toQueryString()
        assertEquals("year=2016&resolution=4k&dynamic_range=dolby_vision", query)
        assertEquals(params, LibraryParams.parse(query))
        assertEquals(
            LibraryQuery(LibrarySort.Title, SortOrder.Ascending, year = 2016, resolution = ResolutionFilter.Uhd, dynamicRange = DynamicRangeFilter.DolbyVision),
            params.query(),
        )
        for (r in ResolutionFilter.entries) assertEquals(r, LibraryParams.parse("resolution=${r.wire}").resolution)
        for (d in DynamicRangeFilter.entries) assertEquals(d, LibraryParams.parse("dynamic_range=${d.wire}").dynamicRange)
    }

    @Test
    fun aStoredResolutionOrDynamicRangeTheServerWouldRefuseIsDropped() {
        assertEquals(LibraryParams(genre = "Drama"), LibraryParams.parse("genre=Drama&resolution=8k&dynamic_range=hdr12"))
        assertEquals(LibraryParams(), LibraryParams.parse("resolution=4K&dynamic_range=Dolby+Vision"))
        assertEquals(LibraryParams(), LibraryParams.parse("resolution=&dynamic_range="))
    }

    @Test
    fun resolutionAndDynamicRangeAreFilters() {
        for (params in listOf(LibraryParams(resolution = ResolutionFilter.Sd), LibraryParams(dynamicRange = DynamicRangeFilter.Hdr))) {
            assertTrue(params.filtered)
            assertFalse(params.cleared().filtered)
        }
        val both = LibraryParams(sort = LibrarySort.Added, resolution = ResolutionFilter.Hd, dynamicRange = DynamicRangeFilter.Hlg)
        assertEquals(LibraryParams(sort = LibrarySort.Added), both.cleared())
    }

    @Test
    fun postersCarryBadgesOnlyByBitrateOrFilteredByWhatTheyShow() {
        assertFalse(LibraryParams().badges)
        assertFalse(LibraryParams(sort = LibrarySort.Added, watched = false, genre = "Drama", year = 1999).badges)
        assertTrue(LibraryParams(sort = LibrarySort.Bitrate).badges)
        assertTrue(LibraryParams(resolution = ResolutionFilter.Uhd).badges)
        assertTrue(LibraryParams(dynamicRange = DynamicRangeFilter.Sdr).badges)
    }

    @Test
    fun ordersAtTheirDefaultAreLeftOut() {
        assertEquals("sort=added", LibraryParams(sort = LibrarySort.Added, order = SortOrder.Descending).toQueryString())
        assertEquals("order=desc", LibraryParams(order = SortOrder.Descending).toQueryString())
        assertEquals("tab=collections", LibraryParams(tab = LibraryTab.Collections).toQueryString())
    }

    @Test
    fun sortsHaveTheWebsDefaultOrders() {
        assertEquals(SortOrder.Ascending, LibraryParams(sort = LibrarySort.Title).effectiveOrder)
        for (sort in LibrarySort.entries - LibrarySort.Title) {
            assertEquals(sort.name, SortOrder.Descending, LibraryParams(sort = sort).effectiveOrder)
        }
        // Choosing a sort forgets the order chosen for the one before.
        val flipped = LibraryParams(sort = LibrarySort.Year).flipped()
        assertEquals(SortOrder.Ascending, flipped.effectiveOrder)
        assertEquals(SortOrder.Descending, flipped.sortedBy(LibrarySort.Rating).effectiveOrder)
    }

    @Test
    fun unknownValuesFallBack() {
        val params = LibraryParams.parse("tab=nope&sort=loudness&order=up&watched=maybe&year=soon&genre=")
        assertEquals(LibraryParams(), params)
        // A route's tab, unless the query names one.
        assertEquals(LibraryTab.Recommended, LibraryParams.parse("", LibraryTab.Recommended).tab)
        assertEquals(LibraryTab.Collections, LibraryParams.parse("tab=collections", LibraryTab.Recommended).tab)
    }

    @Test
    fun watchedIsTheWebsAndTheListingAsksForUnwatched() {
        assertEquals(true, LibraryParams(watched = false).query().unwatched)
        assertEquals(false, LibraryParams(watched = true).query().unwatched)
        assertEquals(null, LibraryParams().query().unwatched)
    }

    @Test
    fun eachKindHasTheWebsSorts() {
        assertEquals(9, LibraryParams.sortsFor(LibraryKind.Movies).size)
        assertFalse(LibrarySort.Duration in LibraryParams.sortsFor(LibraryKind.Shows))
        assertTrue(LibrarySort.Bitrate in LibraryParams.sortsFor(LibraryKind.Shows))
        assertEquals(
            listOf(LibrarySort.Title, LibrarySort.Added, LibrarySort.UserRating, LibrarySort.LastPlayed),
            LibraryParams.sortsFor(LibraryKind.Music),
        )
        assertEquals(listOf(LibraryTab.Recommended, LibraryTab.Library), LibraryParams.tabsFor(LibraryKind.Music))
    }

    @Test
    fun musicKeepsNoFiltersOrCollections() {
        val params = LibraryParams(
            tab = LibraryTab.Collections,
            sort = LibrarySort.Bitrate,
            order = SortOrder.Ascending,
            watched = false,
            genre = "Jazz",
            resolution = ResolutionFilter.Uhd,
            dynamicRange = DynamicRangeFilter.Hdr,
        )
        assertEquals(LibraryParams(tab = LibraryTab.Library), params.validFor(LibraryKind.Music))
        // Shows keep them, as movies do.
        val shows = LibraryParams(resolution = ResolutionFilter.Uhd, dynamicRange = DynamicRangeFilter.Hdr)
        assertEquals(shows, shows.validFor(LibraryKind.Shows))
        // Shows can't sort by duration: back to titles, in their order.
        assertEquals(LibraryParams(), LibraryParams(sort = LibrarySort.Duration, order = SortOrder.Descending).validFor(LibraryKind.Shows))
        // What a kind offers stays as it is.
        val movies = LibraryParams(sort = LibrarySort.Duration, order = SortOrder.Ascending, year = 2001)
        assertEquals(movies, movies.validFor(LibraryKind.Movies))
    }

    @Test
    fun aMusicLibrarysAlbumsAreListAlbumsInTheWebsAddress() {
        val albums = LibraryParams(sort = LibrarySort.Year, listing = MusicListing.Albums)
        val query = albums.toQueryString()
        assertEquals("list=albums&sort=year", query)
        assertEquals(albums, LibraryParams.parse(query))
        assertEquals("tab=recommended&list=albums", LibraryParams(tab = LibraryTab.Recommended, listing = MusicListing.Albums).toQueryString())
        // Artists are the listing as it comes: never named. Anything else is artists too.
        assertEquals("", LibraryParams(listing = MusicListing.Artists).toQueryString())
        assertEquals(LibraryParams(), LibraryParams.parse("list=artists"))
        assertEquals(LibraryParams(), LibraryParams.parse("list=tracks"))
        // The listing asks for albums; artists are the library's own items.
        assertEquals(LibraryQuery(LibrarySort.Year, SortOrder.Descending, kind = ItemKind.Album), albums.query())
        assertNull(LibraryParams().query().kind)
    }

    @Test
    fun albumsHaveTheirOwnSorts() {
        assertEquals(
            listOf(LibrarySort.Title, LibrarySort.Year, LibrarySort.Added, LibrarySort.UserRating, LibrarySort.LastPlayed),
            LibraryParams.sortsFor(LibraryKind.Music, MusicListing.Albums),
        )
        // By year: albums, not artists.
        val byYear = LibraryParams(sort = LibrarySort.Year, order = SortOrder.Ascending, listing = MusicListing.Albums)
        assertEquals(byYear, byYear.validFor(LibraryKind.Music))
        assertEquals(LibraryParams(), byYear.copy(listing = MusicListing.Artists).validFor(LibraryKind.Music))
    }

    @Test
    fun switchingTheListingStartsByTitleFromAToZ() {
        val artists = LibraryParams(sort = LibrarySort.LastPlayed, order = SortOrder.Ascending)
        assertEquals(LibraryParams(listing = MusicListing.Albums), artists.listed(MusicListing.Albums))
        val albums = LibraryParams(sort = LibrarySort.Year, listing = MusicListing.Albums)
        assertEquals(LibraryParams(), albums.listed(MusicListing.Artists))
    }

    @Test
    fun onlyMusicListsAlbums() {
        val albums = LibraryParams(sort = LibrarySort.Year, listing = MusicListing.Albums)
        // Audiobooks are audio too, but have no albums: their books by year.
        assertEquals(LibraryParams(sort = LibrarySort.Year), albums.validFor(LibraryKind.Audiobooks))
        assertEquals(LibraryParams(sort = LibrarySort.Year), albums.validFor(LibraryKind.Movies))
        assertNull(albums.validFor(LibraryKind.Shows).query().kind)
    }

    @Test
    fun clearingKeepsTheSort() {
        val params = LibraryParams(sort = LibrarySort.Rating, watched = true, genre = "Drama", year = 2020)
        assertTrue(params.filtered)
        assertEquals(LibraryParams(sort = LibrarySort.Rating), params.cleared())
        assertFalse(params.cleared().filtered)
    }
}

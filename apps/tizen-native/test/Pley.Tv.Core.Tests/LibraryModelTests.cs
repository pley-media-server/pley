using System;
using System.Collections.Generic;
using System.Linq;
using Pley.Tv.Core.Api;
using Pley.Tv.Core.Net;
using Pley.Tv.Core.Ui;
using Xunit;
using static Pley.Tv.Core.Tests.LibraryKit;

namespace Pley.Tv.Core.Tests;

/// <summary>A library page and its listing: the Android app's LibraryViewModelTest and LibraryItemsTest.</summary>
public class LibraryModelTests
{
    readonly FakeLibraries data = new FakeLibraries(Movies, Music);
    readonly FakeScheduler scheduler = new FakeScheduler();

    LibraryModel Model(long libraryId = 1, LibraryTab? tab = null, string? saved = null, string? view = null, int windowAbove = LibraryModel.DefaultWindowAbove) =>
        new LibraryModel(data, libraryId, scheduler, tab, view, saved, windowAbove);

    static GridCells Cells(LibraryModel model) => Assert.IsType<Loadable<GridCells>.Ready>(model.State.Value.Grid.Cells).Data;

    static LibraryQuery Whole(LibraryQuery q) => q with { Offset = 0, Limit = null };

    LibraryQuery LastAsked => Whole(data.Asked.Last());

    [Fact]
    public void The_grid_is_sized_from_the_total_with_a_window_in_it()
    {
        data.Set(ByTitle, 9_000);
        var model = Model();
        var cells = Cells(model);
        Assert.Equal(9_000, cells.Total);
        Assert.Equal(1L, cells[0]!.Id);
        Assert.Null(cells[3_000]);
        Assert.Equal(-3_001L, cells.Key(3_000));
        // A windowed listing has no A to Z: not every title is known.
        Assert.Null(model.State.Value.Grid.Index);

        model.Showing(6_200);
        cells = Cells(model);
        Assert.Equal(9_000, cells.Total);
        Assert.Equal(6_201L, cells[6_200]!.Id);
        Assert.Equal(6_201L, cells.Key(6_200));
        Assert.Null(cells[0]);
        Assert.Equal(-1L, cells.Key(0));
    }

    [Fact]
    public void A_complete_listing_by_title_has_its_a_to_z()
    {
        var titles = Enumerable.Range(1, 40).Select(i => Movie(i, i <= 20 ? $"Alien {i}" : $"Zodiac {i}")).ToList();
        data.Set(ByTitle, titles);
        var model = Model();
        var index = model.State.Value.Grid.Index;
        Assert.NotNull(index);
        Assert.Equal(20, index!.PositionOf(AlphaIndex.Letters.ToList().IndexOf("Z")));
        // By year, none.
        var byYear = new LibraryQuery { Sort = LibrarySort.Year, Order = SortOrder.Descending };
        data.Set(byYear, titles);
        model.SortBy(LibrarySort.Year);
        Assert.Equal(byYear, LastAsked);
        Assert.Null(model.State.Value.Grid.Index);
    }

    [Fact]
    public void Short_listings_have_no_a_to_z()
    {
        data.Set(ByTitle, 30);
        var model = Model();
        Assert.Equal(30, Cells(model).Total);
        Assert.Null(model.State.Value.Grid.Index);
    }

    [Fact]
    public void Sorted_by_bitrate_tiles_say_what_the_files_are_like()
    {
        var byBitrate = new LibraryQuery { Sort = LibrarySort.Bitrate, Order = SortOrder.Descending };
        var media = new MediaSummary { Bitrate = 42_000_000, Size = 25_125_558_682, Width = 3840, Height = 2160, VideoCodec = "hevc", DynamicRange = "dolby_vision" };
        data.Set(byBitrate, new[] { Movie(7) with { Media = media } });
        var model = Model(saved: "sort=bitrate");
        Assert.Equal(TileLook.Bitrate, model.State.Value.Grid.Look);
        var tile = Cells(model)[0]!;
        Assert.Equal("42 Mbps · 23.4 GB", tile.Subtitle);
        Assert.Equal(new[] { "4K", "DV" }, tile.Badges);
        Assert.EndsWith(", 42 Mbps · 23.4 GB", tile.Description);
    }

    [Fact]
    public void Posters_carry_quality_badges_only_when_the_listing_is_about_the_files_quality()
    {
        var media = new MediaSummary { Bitrate = 42_000_000, Width = 3840, Height = 2160, VideoCodec = "hevc", DynamicRange = "dolby_vision" };
        data.Set(ByTitle, new[] { Movie(7) with { Media = media } });
        var model = Model();
        // Every listing has its files' summary; a plain grid says nothing of it.
        Assert.Equal(TileLook.Poster, model.State.Value.Grid.Look);
        Assert.Empty(Cells(model)[0]!.Badges);

        data.Set(ByTitle with { Resolution = "4k" }, new[] { Movie(7) with { Media = media } });
        model.SetResolution("4k");
        Assert.Equal(TileLook.Quality, model.State.Value.Grid.Look);
        var tile = Cells(model)[0]!;
        Assert.Equal(new[] { "4K", "DV" }, tile.Badges);
        // No files' line: that is the bitrate sort's.
        Assert.Equal("", tile.Subtitle);

        data.Set(ByTitle with { DynamicRange = "hdr" }, new[] { Movie(7) with { Media = media } });
        model.SetResolution(null);
        model.SetDynamicRange("hdr");
        Assert.Equal(new[] { "4K", "DV" }, Cells(model)[0]!.Badges);

        // Genre, year and watched state aren't about quality.
        var byGenre = ByTitle with { Watched = false, Genre = "Comedy", Year = 1999 };
        data.Set(byGenre, new[] { Movie(7) with { Media = media } });
        model.ClearFilters();
        model.SetWatched(false);
        model.SetGenre("Comedy");
        model.SetYear(1999);
        Assert.Equal(TileLook.Poster, model.State.Value.Grid.Look);
        Assert.Empty(Cells(model)[0]!.Badges);
    }

    [Fact]
    public void Recommended_rows_carry_no_quality_badges()
    {
        var media = new MediaSummary { Width = 3840, Height = 2160, DynamicRange = "hdr10" };
        data.SetHubs(1, new Hub { Key = "recently_added:1", Title = "Recently Added", LibraryId = 1, Items = new[] { Movie(3) with { Media = media } } });
        var model = Model(saved: "tab=recommended&sort=bitrate&resolution=4k");
        var rows = Assert.IsType<Loadable<IReadOnlyList<LibraryRow>>.Ready>(model.State.Value.Recommended).Data;
        Assert.Empty(rows[0].Tiles[0].Badges);
        Assert.Empty(LibraryRules.Tile(Movie(3) with { Media = media }, TileLook.Poster, FakeLibraries.Server).Badges);
    }

    [Fact]
    public void Resolution_and_dynamic_range_filter_the_listing_as_the_server_offers_them()
    {
        data.FiltersAnswer = new FiltersAnswer(new[] { "Drama" }, new[] { 1999 })
        {
            Resolutions = new[] { "4k", "1080", "8k" },
            DynamicRanges = new[] { "hdr", "dolby_vision", "sdr" },
        };
        var model = Model();
        // Those the app has words for, in the server's order.
        Assert.Equal(new[] { "4k", "1080" }, model.State.Value.Filters.Resolutions);
        Assert.Equal(new[] { "hdr", "dolby_vision", "sdr" }, model.State.Value.Filters.DynamicRanges);

        var filter = LibraryText.Panel(LibraryPanel.Filter, model.State.Value);
        Assert.Equal(new PanelOutcome.Show(LibraryPanel.Resolution), model.Choose(filter.Rows.Single(r => r.Kind == LibraryRowKind.Resolutions)));
        Assert.Equal(new PanelOutcome.Show(LibraryPanel.DynamicRange), model.Choose(filter.Rows.Single(r => r.Kind == LibraryRowKind.DynamicRanges)));
        var resolutions = LibraryText.Panel(LibraryPanel.Resolution, model.State.Value);
        Assert.Equal(new PanelOutcome.Close(), model.Choose(resolutions.Rows.Single(r => r.Label == "4K")));
        var ranges = LibraryText.Panel(LibraryPanel.DynamicRange, model.State.Value);
        Assert.Equal(new PanelOutcome.Close(), model.Choose(ranges.Rows.Single(r => r.Label == "Dolby Vision")));
        Assert.Equal(ByTitle with { Resolution = "4k", DynamicRange = "dolby_vision" }, LastAsked);
        Assert.True(model.State.Value.Filtered);
        Assert.Equal("resolution=4k&dynamic_range=dolby_vision", data.Kept[1]);
        Assert.Equal(new SaveSmartPlaylistPage(1, "resolution=4k&dynamicRange=dolby_vision&sort=titleSort"), model.SaveAs());

        // "All resolutions" takes it off.
        model.Choose(LibraryText.Panel(LibraryPanel.Resolution, model.State.Value).Rows[0]);
        Assert.Equal(ByTitle with { DynamicRange = "dolby_vision" }, LastAsked);
        model.ClearFilters();
        Assert.Equal(ByTitle, LastAsked);
        Assert.False(data.Kept.ContainsKey(1));
    }

    [Fact]
    public void A_library_opens_with_the_quality_it_was_left_in_but_not_one_the_server_doesnt_name()
    {
        data.Kept[1] = "resolution=720&dynamic_range=hlg";
        Assert.Equal(new LibraryParams(Resolution: "720", DynamicRange: "hlg"), Model().State.Value.Params);
        data.Kept[1] = "resolution=8k&dynamic_range=hdr12&genre=Drama";
        Assert.Equal(new LibraryParams(Genre: "Drama"), Model().State.Value.Params);
        // Music has none.
        Assert.Equal(new LibraryParams(), Model(libraryId: 2, saved: "resolution=4k&dynamic_range=hdr").State.Value.Params);
    }

    [Fact]
    public void Filters_change_the_listing_and_save_as_carries_them()
    {
        var model = Model();
        Assert.Equal(new[] { "Comedy", "Drama" }, model.State.Value.Filters.Genres);
        model.SetWatched(false);
        model.SetGenre("Comedy");
        model.SetYear(1999);
        Assert.Equal(ByTitle with { Watched = false, Genre = "Comedy", Year = 1999 }, LastAsked);
        Assert.True(model.State.Value.Filtered);
        Assert.Equal("watched=false&genre=Comedy&year=1999", model.State.Value.Params.ToQueryString());
        Assert.Equal(new SaveSmartPlaylistPage(1, "genre=Comedy&year=1999&unwatched=1&sort=titleSort"), model.SaveAs());
        model.ClearFilters();
        Assert.Equal(ByTitle, LastAsked);
    }

    [Fact]
    public void A_saved_page_comes_back_as_it_was()
    {
        var model = Model(tab: LibraryTab.Library, saved: "tab=collections&sort=year&order=asc");
        Assert.Equal(new LibraryParams(LibraryTab.Collections, LibrarySort.Year, SortOrder.Ascending), model.State.Value.Params);
    }

    [Fact]
    public void A_library_opens_as_it_was_left()
    {
        data.Kept[1] = "sort=added&watched=false";
        var model = Model(tab: LibraryTab.Library);
        Assert.Equal(new LibraryParams(Sort: LibrarySort.Added, Watched: false), model.State.Value.Params);
        // Read before the listing: it isn't asked for twice.
        Assert.Equal(new[] { new LibraryQuery { Sort = LibrarySort.Added, Order = SortOrder.Descending, Watched = false } }, data.Asked.Select(Whole).Distinct());
    }

    [Fact]
    public void What_is_chosen_is_how_the_library_opens_next_time()
    {
        var model = Model();
        Assert.Empty(data.Kept);
        model.SortBy(LibrarySort.Year);
        model.SetGenre("Comedy");
        model.Select(LibraryTab.Recommended);
        Assert.Equal("tab=recommended&sort=year&genre=Comedy", data.Kept[1]);
        model.ClearFilters();
        model.SortBy(LibrarySort.Title);
        model.Select(LibraryTab.Library);
        // The default view is forgotten.
        Assert.False(data.Kept.ContainsKey(1));
    }

    [Fact]
    public void A_library_opens_on_the_tab_it_was_left_on_unless_opened_on_one()
    {
        data.Kept[1] = "tab=recommended";
        data.Kept[3] = "tab=collections&sort=added";
        var left = Model();
        Assert.Equal(LibraryTab.Recommended, left.State.Value.Params.Tab);
        Assert.Equal(LibraryTab.Recommended, left.State.Value.OpenedOn);
        // Another library keeps its own.
        var other = Model(libraryId: 3);
        Assert.Equal(new LibraryParams(LibraryTab.Collections, LibrarySort.Added), other.State.Value.Params);
        // Opened on the Library tab, it keeps the sort it was left in.
        var opened = Model(libraryId: 3, tab: LibraryTab.Library);
        Assert.Equal(new LibraryParams(LibraryTab.Library, LibrarySort.Added), opened.State.Value.Params);
    }

    [Fact]
    public void See_all_opens_in_the_rows_order_not_the_one_the_library_was_left_in()
    {
        data.Kept[1] = "sort=year&watched=false&genre=Comedy";
        var model = new LibraryModel(data, new PageKey.Library(1, LibraryTab.Library, "sort=added&order=desc"), scheduler);
        Assert.Equal(LibraryTab.Library, model.State.Value.OpenedOn);
        Assert.Equal(new LibraryParams(LibraryTab.Library, LibrarySort.Added, SortOrder.Descending), model.State.Value.Params);
        // What the library was left in stays.
        Assert.Equal("sort=year&watched=false&genre=Comedy", data.Kept[1]);
    }

    [Fact]
    public void A_recommended_rows_see_all_shows_the_library_tab_in_its_order()
    {
        data.SetHubs(1, new Hub { Key = "recently_added:1", Title = "Recently Added", LibraryId = 1, Items = new[] { Movie(3) } },
            new Hub { Key = "continue_watching:1", Title = "Continue Watching", LibraryId = 1, Items = new[] { Movie(4) } });
        var model = Model(tab: LibraryTab.Recommended, saved: "tab=recommended&watched=false");
        var rows = Assert.IsType<Loadable<IReadOnlyList<LibraryRow>>.Ready>(model.State.Value.Recommended).Data;
        Assert.Equal(new[] { "sort=added&order=desc", null }, rows.Select(r => r.SeeAll));
        model.SeeAll(rows[0].SeeAll!);
        Assert.Equal(new LibraryParams(LibraryTab.Library, LibrarySort.Added, SortOrder.Descending), model.State.Value.Params);
    }

    [Fact]
    public void Nothing_kept_opens_on_library()
    {
        var model = Model();
        Assert.Equal(LibraryTab.Library, model.State.Value.Params.Tab);
        Assert.Equal(LibraryTab.Library, model.State.Value.OpenedOn);
    }

    [Fact]
    public void A_page_that_comes_back_keeps_its_own_view()
    {
        data.Kept[1] = "sort=added";
        var model = Model(saved: "sort=year");
        Assert.Equal(LibrarySort.Year, model.State.Value.Params.Sort);
        Assert.Equal("sort=added", data.Kept[1]);
    }

    [Fact]
    public void Tabs_read_only_once_shown()
    {
        data.SetHubs(1, new Hub { Key = "continue_watching:1", Title = "Continue Watching", LibraryId = 1, Items = new[] { Movie(3) } },
            new Hub { Key = "top_rated:1", Title = "Top Rated", LibraryId = 1, Items = new[] { Movie(4) } },
            new Hub { Key = "recently_released:1", Title = "Recently Released", LibraryId = 1 });
        data.SetCollections(1, Collection(9, "Alien Collection", 4));
        var model = Model();
        Assert.Equal(0, data.HubAsks);
        Assert.Equal(0, data.CollectionAsks);
        Assert.IsType<Loadable<IReadOnlyList<LibraryRow>>.Loading>(model.State.Value.Recommended);

        model.Select(LibraryTab.Recommended);
        Assert.Equal(1, data.HubAsks);
        var rows = Assert.IsType<Loadable<IReadOnlyList<LibraryRow>>.Ready>(model.State.Value.Recommended).Data;
        // An empty row isn't shown, and no row of every collection ends it.
        Assert.Equal(new[] { "continue_watching:1", "top_rated:1" }, rows.Select(r => r.Key));
        Assert.Equal(TileLook.Landscape, rows[0].Look);
        Assert.True(rows[0].ContinueWatching);
        Assert.Equal(TileKind.Poster, rows[1].Kind);
        Assert.Equal(0, data.CollectionAsks);

        model.Select(LibraryTab.Collections);
        Assert.Equal(1, data.CollectionAsks);
        Assert.Equal(1, data.CategoryAsks);
        var view = Assert.IsType<Loadable<CollectionsView>.Ready>(model.State.Value.Collections).Data;
        var only = Assert.Single(Assert.Single(view.Groups).Collections);
        Assert.Equal((9L, 4L, "Alien Collection", "4 movies"), (only.Id, only.Count, only.Tile.Title, only.Tile.Subtitle));
        Assert.Equal(new[] { FakeLibraries.Server + "/api/collections/9/images/poster" }, only.Tile.Images);

        // Shown again, they don't read again.
        model.Select(LibraryTab.Library);
        model.Select(LibraryTab.Recommended);
        model.Select(LibraryTab.Collections);
        Assert.Equal(1, data.HubAsks);
        Assert.Equal(1, data.CollectionAsks);
        Assert.Equal(1, data.CategoryAsks);
    }

    [Fact]
    public void A_recommended_row_of_a_collection_opens_it()
    {
        data.SetHubs(1, new Hub { Key = "collection:9", Title = "Alien", LibraryId = 1, Items = new[] { Movie(3) }, CollectionIds = new long[] { 9 } });
        var model = Model(tab: LibraryTab.Recommended);
        var row = Assert.Single(Assert.IsType<Loadable<IReadOnlyList<LibraryRow>>.Ready>(model.State.Value.Recommended).Data);
        Assert.Equal(new PageKey.Collection(9), row.Collection);
        Assert.Null(row.SeeAll);
    }

    static readonly CollectionCategory Highlights = new CollectionCategory(1, "highlights", "Highlights");
    static readonly CollectionCategory BoxSets = new CollectionCategory(2, "box_sets", "Box sets");
    static readonly CollectionCategory Other = new CollectionCategory(3, "other", "Other");

    static Collection Of(long id, CollectionCategory? category) =>
        LibraryKit.Collection(id, $"Collection {id}", 2) with { Category = category == null ? null : new CategoryRef(category.Id, category.Key, category.Title) };

    [Fact]
    public void The_collections_tab_waits_for_the_categories_then_groups_by_them()
    {
        data.SetCollections(1, Of(10, BoxSets), Of(11, Other), Of(12, Highlights));
        data.HoldCategories();
        var model = Model(tab: LibraryTab.Collections);
        Assert.IsType<Loadable<CollectionsView>.Loading>(model.State.Value.Collections);
        Assert.Empty(LibraryText.CollectionChips(model.State.Value));

        // Other is the server's, before Box sets where its list puts it.
        data.SetCategories(Highlights, Other, BoxSets);
        var view = Assert.IsType<Loadable<CollectionsView>.Ready>(model.State.Value.Collections).Data;
        Assert.True(view.Headed);
        Assert.Equal(new[] { "Highlights", "Other", "Box sets" }, view.Groups.Select(LibraryText.GroupTitle));
        Assert.Equal(new long[] { 12, 11, 10 }, view.Groups.SelectMany(g => g.Collections).Select(c => c.Id));
        Assert.Equal("3 collections", LibraryText.CollectionsCountLine(model.State.Value));
    }

    [Fact]
    public void Without_the_categories_the_collections_group_by_their_own_as_they_come()
    {
        data.SetCollections(1, Of(10, BoxSets), Of(11, Other), Of(12, BoxSets));
        data.CategoriesFailure = new NetworkException(NetworkFailure.NothingAnswers);
        var model = Model(tab: LibraryTab.Collections);
        var view = Assert.IsType<Loadable<CollectionsView>.Ready>(model.State.Value.Collections).Data;
        Assert.Equal(new[] { "Box sets", "Other" }, view.Groups.Select(LibraryText.GroupTitle));
        Assert.Equal(new long[] { 10, 12, 11 }, view.Groups.SelectMany(g => g.Collections).Select(c => c.Id));
    }

    [Fact]
    public void A_server_older_than_categories_shows_every_collection_under_no_heading()
    {
        data.SetCollections(1, Of(10, null), Of(11, null));
        data.CategoriesFailure = new NetworkException(NetworkFailure.NothingAnswers);
        var model = Model(tab: LibraryTab.Collections);
        var view = Assert.IsType<Loadable<CollectionsView>.Ready>(model.State.Value.Collections).Data;
        Assert.False(view.Headed);
        Assert.False(view.Offered);
        Assert.Equal(new long[] { 10, 11 }, Assert.Single(view.Groups).Collections.Select(c => c.Id));
        Assert.Empty(LibraryText.CollectionChips(model.State.Value));
    }

    [Fact]
    public void A_server_from_before_categories_shows_every_collection_in_one_grid()
    {
        // Its GET /api/collection-categories answers 404 "no such endpoint": no categories, the tab as it was.
        data.SetCollections(1, LibraryKit.Collection(10, "Alien Collection", 4), LibraryKit.Collection(11, "Loose", 2));
        data.CategoriesFailure = new ApiException(404, "not_found", "no such endpoint");
        var model = Model(tab: LibraryTab.Collections);
        var view = Assert.IsType<Loadable<CollectionsView>.Ready>(model.State.Value.Collections).Data;
        Assert.False(view.Headed);
        Assert.Equal(new long[] { 10, 11 }, Assert.Single(view.Groups).Collections.Select(c => c.Id));
        Assert.Empty(LibraryText.CollectionChips(model.State.Value));
        Assert.Null(LibraryText.CollectionsMessage(model.State.Value));
        Assert.Equal("2 collections", LibraryText.CollectionsCountLine(model.State.Value));
    }

    [Fact]
    public void The_category_chip_narrows_the_collections_and_clear_filters_shows_them_all()
    {
        data.SetCollections(1, Of(10, BoxSets), Of(11, Other), Of(12, Highlights));
        data.SetCategories(Highlights, Other, BoxSets);
        var model = Model(tab: LibraryTab.Collections);
        var chip = Assert.Single(LibraryText.CollectionChips(model.State.Value));
        Assert.Equal(new LibraryChip(LibraryChipKind.CollectionCategory, "Category"), chip);
        Assert.Equal(LibraryPanel.CollectionCategory, LibraryText.PanelOf(chip.Kind));

        var panel = LibraryText.Panel(LibraryPanel.CollectionCategory, model.State.Value);
        Assert.Equal("Category", panel.Title);
        Assert.Equal(new[] { "All categories", "Highlights", "Other", "Box sets" }, panel.Rows.Select(r => r.Label));
        Assert.Equal(0, panel.Focus);
        Assert.IsType<PanelOutcome.Close>(model.Choose(panel.Rows[2]));

        var view = Assert.IsType<Loadable<CollectionsView>.Ready>(model.State.Value.Collections).Data;
        Assert.Equal(new CategoryChoice.Of(Other.Id), view.Category);
        Assert.Equal(new long[] { 11 }, Assert.Single(view.Groups).Collections.Select(c => c.Id));
        Assert.Equal(new[] { new LibraryChip(LibraryChipKind.CollectionCategory, "Other", Selected: true), new LibraryChip(LibraryChipKind.CollectionClear, "Clear filters", Icon: "x") },
            LibraryText.CollectionChips(model.State.Value));
        Assert.Equal("1 collection", LibraryText.CollectionsCountLine(model.State.Value));
        var again = LibraryText.Panel(LibraryPanel.CollectionCategory, model.State.Value);
        Assert.Equal(2, again.Focus);
        Assert.True(again.Rows[2].Checked);

        model.ClearCollectionFilters();
        Assert.False(Assert.IsType<Loadable<CollectionsView>.Ready>(model.State.Value.Collections).Data.Filtered);
    }

    [Fact]
    public void Clearing_the_only_category_takes_the_chips_away()
    {
        // LibraryScreen moves focus from Clear filters to the collections when this happens.
        data.SetCollections(1, Of(10, BoxSets), Of(12, BoxSets));
        data.SetCategories(Highlights, BoxSets);
        var model = Model(tab: LibraryTab.Collections);
        Assert.Empty(LibraryText.CollectionChips(model.State.Value));
        model.SetCollectionCategory(new CategoryChoice.Of(BoxSets.Id));
        Assert.Equal(new[] { LibraryChipKind.CollectionCategory, LibraryChipKind.CollectionClear }, LibraryText.CollectionChips(model.State.Value).Select(c => c.Kind));
        model.ClearCollectionFilters();
        Assert.Empty(LibraryText.CollectionChips(model.State.Value));
    }

    [Fact]
    public void A_chosen_category_left_without_collections_shows_them_all()
    {
        data.SetCollections(1, Of(10, BoxSets), Of(12, Highlights));
        data.SetCategories(Highlights, BoxSets);
        var model = Model(tab: LibraryTab.Collections);
        model.SetCollectionCategory(new CategoryChoice.Of(Highlights.Id));
        Assert.Equal(new[] { "Highlights" }, Assert.IsType<Loadable<CollectionsView>.Ready>(model.State.Value.Collections).Data.Groups.Select(LibraryText.GroupTitle));

        data.SetCollections(1, Of(10, BoxSets));
        data.Changed();
        var view = Assert.IsType<Loadable<CollectionsView>.Ready>(model.State.Value.Collections).Data;
        Assert.Equal(new CategoryChoice.All(), view.Category);
        Assert.Equal(new long[] { 10 }, view.Groups.SelectMany(g => g.Collections).Select(c => c.Id));
    }

    [Fact]
    public void Music_has_no_collections_or_filters_and_opens_artists()
    {
        var model = Model(libraryId: 2, saved: "tab=collections&watched=false&sort=bitrate");
        var state = model.State.Value;
        Assert.Equal(new[] { LibraryTab.Recommended, LibraryTab.Library }, state.Tabs);
        Assert.Equal(new LibraryParams(), state.Params);
        Assert.Equal(ByTitle, LastAsked);
        Assert.Equal(new ArtistPage(5), state.Opens(Artist(5)));
        Assert.Empty(state.Filters.Genres);
        Assert.Equal(TileKind.Square, state.Grid.Kind);
        Assert.Equal(0, data.CollectionAsks);
    }

    [Fact]
    public void A_music_library_lists_its_albums_from_the_top_by_title_and_opens_on_them_again()
    {
        data.Set(ByTitle with { Sort = LibrarySort.Added, Order = SortOrder.Descending }, new[] { Artist(5, "Northbound") });
        var albums = Enumerable.Range(1, 40).Select(i => Album(100 + i, i <= 20 ? $"Afterglow {i}" : $"Zenith {i}", "Northbound", 1990 + i)).ToList();
        data.Set(AlbumsByTitle, albums);
        var model = Model(libraryId: 2, saved: "sort=added");
        Assert.Equal(new[] { MusicListing.Artists, MusicListing.Albums }, model.State.Value.Listings);
        Assert.Equal(4, model.State.Value.Sorts.Count);

        model.SetListing(MusicListing.Albums);
        var state = model.State.Value;
        // From the top, by title, A to Z: artists and albums sort by different things.
        Assert.Equal(new LibraryParams(Listing: MusicListing.Albums), state.Params);
        Assert.Equal(AlbumsByTitle, LastAsked);
        Assert.Equal(new LibraryQuery { Kind = "album", Sort = LibrarySort.Title, Order = SortOrder.Ascending, Offset = 0, Limit = 200 }, data.Asked.Last());
        Assert.Contains(LibrarySort.Year, state.Sorts);
        // Each tile by its own kind: an album's square says its artist and year, and opens the album.
        Assert.Equal(TileKind.Square, state.Grid.Kind);
        var tile = Cells(model)[0]!;
        Assert.Equal(("Afterglow 1", "Northbound · 1991"), (tile.Title, tile.Subtitle));
        Assert.Equal(new AlbumPage(101), state.Opens(albums[0]));
        // The A to Z goes through the albums by title.
        Assert.Equal(20, state.Grid.Index!.PositionOf(AlphaIndex.Letters.ToList().IndexOf("Z")));
        // Kept as the web keeps it.
        Assert.Equal("list=albums", data.Kept[2]);

        // The listing shown changes nothing.
        var asked = data.Asked.Count;
        model.SortBy(LibrarySort.Year);
        model.SetListing(MusicListing.Albums);
        Assert.Equal(LibrarySort.Year, model.State.Value.Params.Sort);
        Assert.Equal(AlbumsByTitle with { Sort = LibrarySort.Year, Order = SortOrder.Descending }, LastAsked);
        Assert.Equal("list=albums&sort=year", data.Kept[2]);
        Assert.Equal(asked + 1, data.Asked.Count);

        // Opened again, the library lists its albums as it was left; a page from before albums lists its artists.
        Assert.Equal(new LibraryParams(Sort: LibrarySort.Year, Listing: MusicListing.Albums), Model(libraryId: 2).State.Value.Params);
        data.Kept[2] = "sort=added";
        Assert.Equal(MusicListing.Artists, Model(libraryId: 2).State.Value.Params.Listing);

        model.SetListing(MusicListing.Artists);
        Assert.Equal(new LibraryParams(), model.State.Value.Params);
        Assert.Equal(ByTitle, LastAsked);
        Assert.False(data.Kept.ContainsKey(2));
    }

    [Fact]
    public void Only_music_lists_albums()
    {
        var model = Model(saved: "list=albums&sort=year");
        Assert.Empty(model.State.Value.Listings);
        Assert.Equal(new LibraryParams(Sort: LibrarySort.Year), model.State.Value.Params);
        Assert.Equal(ByTitle with { Sort = LibrarySort.Year, Order = SortOrder.Descending }, LastAsked);
        Assert.Equal(new PageKey.Item(7), model.State.Value.Opens(Movie(7)));
    }

    [Fact]
    public void An_unknown_library_is_missing()
    {
        var model = Model(libraryId: 42);
        Assert.True(model.State.Value.Missing);
        // Nothing is listed for it.
        Assert.Empty(data.Asked);
    }

    [Fact]
    public void Libraries_that_could_not_be_read_say_why_until_they_are()
    {
        data.Libraries.Value = null;
        var error = new ApiException(500, "internal", "the server failed");
        data.LibrariesError.Value = error;
        var model = Model();
        Assert.Same(error, model.State.Value.LibraryError);
        Assert.False(model.State.Value.Missing);
        Assert.Equal(MessageAction.Retry, LibraryText.PageMessage(model.State.Value)!.Action);
        model.Retry();
        Assert.Equal(1, data.Refreshes);
        data.Libraries.Value = new[] { Movies };
        data.LibrariesError.Value = null;
        Assert.Null(model.State.Value.LibraryError);
        Assert.Equal("Movies", model.State.Value.Library!.Name);
    }

    [Fact]
    public void Density_is_the_tvs_setting()
    {
        var model = Model();
        Assert.Equal(GridDensity.Medium, model.State.Value.Density);
        model.SetDensity(GridDensity.Large);
        Assert.Equal(GridDensity.Large, data.Settings.Value.GridDensity);
        Assert.Equal(GridDensity.Large, model.State.Value.Density);
    }

    [Fact]
    public void A_failed_listing_says_why_and_retry_reads_it_again()
    {
        var error = new ApiException(500, "internal", "the server failed");
        data.Fail(ByTitle, error);
        var model = Model();
        var failed = Assert.IsType<Loadable<GridCells>.Failed>(model.State.Value.Grid.Cells);
        Assert.Same(error, failed.Error);
        Assert.Equal(new LibraryMessage(LibraryText.Failed, "The server failed.", MessageAction.Retry), LibraryText.GridMessage(model.State.Value));
        data.Set(ByTitle, 10);
        model.Retry();
        Assert.Equal(10, Cells(model).Total);
        Assert.Null(LibraryText.GridMessage(model.State.Value));
    }

    [Fact]
    public void Changes_the_app_hears_read_the_page_again_while_it_shows_what_it_has()
    {
        data.Set(ByTitle, 10);
        var model = Model();
        var asked = data.Asked.Count;
        var seen = new List<LibraryState>();
        model.State.Changed += seen.Add;
        data.Changed();
        Assert.Equal(asked + 1, data.Asked.Count);
        Assert.All(seen, s => Assert.IsType<Loadable<GridCells>.Ready>(s.Grid.Cells));
    }

    [Fact]
    public void A_panels_choices_apply_and_say_what_the_panel_does_next()
    {
        var model = Model();
        var sort = LibraryText.Panel(LibraryPanel.Sort, model.State.Value);
        Assert.IsType<PanelOutcome.Close>(model.Choose(sort.Rows.First(r => r.Value == LibrarySort.Year)));
        Assert.Equal(LibrarySort.Year, model.State.Value.Params.Sort);
        Assert.IsType<PanelOutcome.Close>(model.Choose(sort.Rows.First(r => r.Kind == LibraryRowKind.Order && r.Value == SortOrder.Ascending)));
        Assert.Equal(SortOrder.Ascending, model.State.Value.Params.EffectiveOrder);

        var filter = LibraryText.Panel(LibraryPanel.Filter, model.State.Value);
        Assert.IsType<PanelOutcome.Stay>(model.Choose(filter.Rows.First(r => r.Label == LibraryText.Unwatched)));
        Assert.False(model.State.Value.Params.Watched);
        Assert.Equal(new PanelOutcome.Show(LibraryPanel.Genre), model.Choose(filter.Rows.First(r => r.Kind == LibraryRowKind.Genres)));
        Assert.IsType<PanelOutcome.Close>(model.Choose(LibraryText.Panel(LibraryPanel.Year, model.State.Value).Rows.First(r => r.Value == "1999")));
        Assert.Equal(1999, model.State.Value.Params.Year);
        var saveAs = LibraryText.Panel(LibraryPanel.Filter, model.State.Value).Rows.First(r => r.Kind == LibraryRowKind.SaveAs);
        Assert.Equal(new PanelOutcome.Open(new SaveSmartPlaylistPage(1, "year=1999&unwatched=1&sort=year")), model.Choose(saveAs));

        // The chip: unwatched only, then both again.
        model.ToggleUnwatched();
        Assert.Null(model.State.Value.Params.Watched);
        model.ToggleUnwatched();
        Assert.False(model.State.Value.Params.Watched);
    }

    // ---- the listing (the Android app's LibraryItemsTest)

    [Fact]
    public void The_first_200_come_first_then_pages_of_1000_into_one_list()
    {
        var model = Model();
        var sizes = new List<int>();
        model.State.Changed += s =>
        {
            if (s.Grid.Cells is Loadable<GridCells>.Ready r && (sizes.Count == 0 || sizes[sizes.Count - 1] != r.Data.Loaded)) sizes.Add(r.Data.Loaded);
        };
        data.Set(ByTitle, 3_500);
        Assert.Equal(new[] { 200, 2_200, 3_500 }, sizes);
        Assert.Equal(new[] { (0, 200), (200, 1_000), (1_200, 1_000), (2_200, 1_000), (3_200, 1_000) },
            data.Asked.Select(q => (q.Offset, q.Limit ?? -1)).OrderBy(p => p.Item1));
        var cells = Cells(model);
        Assert.True(cells.Complete);
        Assert.Equal(Enumerable.Range(1, 3_500).Select(i => (long)i), Enumerable.Range(0, 3_500).Select(cells.IdAt));
        Assert.NotNull(model.State.Value.Grid.Index);
    }

    [Fact]
    public void A_50000_item_library_stays_a_window_of_2000_around_what_the_grid_shows()
    {
        var model = Model();
        var largest = 0;
        model.State.Changed += s => largest = Math.Max(largest, s.Grid.Cells.Value?.Loaded ?? 0);
        data.Set(ByTitle, 50_000);
        var first = Cells(model);
        Assert.False(first.Complete);
        Assert.Equal(50_000, first.Total);
        Assert.Equal(0, first.Offset);
        Assert.Equal(2_000, first.Loaded);
        Assert.Equal(1L, first[0]!.Id);
        Assert.Null(first[30_000]);

        model.Showing(30_000);
        var moved = Cells(model);
        Assert.Equal(30_001L, moved[30_000]!.Id);
        Assert.InRange(moved.Offset, 28_001, 30_000);
        Assert.Equal(2_000, moved.Loaded);

        model.Showing(49_999);
        Assert.Equal(50_000L, Cells(model)[49_999]!.Id);

        // Never more than one window in a list, and only the pages asked for.
        Assert.True(largest <= 2_000);
        Assert.True(data.Asked.Count <= 1 + 6);
    }

    [Fact]
    public void Scrolling_back_reuses_the_pages_read_within_a_few()
    {
        data.Set(ByTitle, 10_000);
        var model = Model();
        model.Showing(5_200);
        var asked = data.Asked.Count;
        model.Showing(1_200);
        model.Showing(5_200);
        // The head, pages 0 and 1, then 4 and 5: nothing asked again on the way back and forth.
        Assert.Equal(5, asked);
        Assert.Equal(asked, data.Asked.Count);
        Assert.Equal(5_201L, Cells(model)[5_200]!.Id);
    }

    [Fact]
    public void A_newer_position_takes_over_from_one_still_being_read()
    {
        data.Set(ByTitle, 50_000);
        var model = Model();
        // The window at 30,000 is still being read when the grid comes back to the start.
        data.Holding = true;
        model.Showing(30_000);
        model.Showing(100);
        data.Release();
        Assert.Equal(0, Cells(model).Offset);
        Assert.Equal(1L, Cells(model)[0]!.Id);
        // What was read is kept for when the grid goes there.
        var asked = data.Asked.Count;
        model.Showing(30_000);
        Assert.Equal(asked, data.Asked.Count);
        Assert.Equal(30_001L, Cells(model)[30_000]!.Id);
    }

    [Fact]
    public void The_smallest_tvs_window_above_2000_items_others_above_5000()
    {
        data.Set(ByTitle, 3_000);
        Assert.False(Cells(Model(windowAbove: LibraryModel.SmallWindowAbove)).Complete);
        Assert.True(Cells(Model()).Complete);
    }

    [Fact]
    public void The_query_goes_to_the_server_as_the_web_sends_it()
    {
        Model(saved: "sort=added&order=desc&watched=false&genre=Drama&year=2016");
        Assert.Equal(new LibraryQuery { Sort = LibrarySort.Added, Order = SortOrder.Descending, Watched = false, Genre = "Drama", Year = 2016, Offset = 0, Limit = 200 },
            data.Asked.First());
    }

    [Fact]
    public void A_listing_that_grows_keeps_the_tiles_it_made()
    {
        var items = Enumerable.Range(1, 1_500).Select(i => Movie(i)).ToList();
        var model = Model();
        TileModel? early = null;
        model.State.Changed += s =>
        {
            if (early == null && s.Grid.Cells is Loadable<GridCells>.Ready r) early = r.Data[0];
        };
        data.Set(ByTitle, items);
        Assert.Equal(1_500, Cells(model).Loaded);
        Assert.Same(early, Cells(model)[0]);
    }

    [Fact]
    public void A_cell_its_actions_took_away_hands_focus_to_its_neighbour()
    {
        data.Set(ByTitle, 3);
        var cells = Cells(Model());
        Assert.Equal(2L, cells.Near(0));
        Assert.Equal(2L, cells.Near(2));
        Assert.Equal(1, cells.PositionOf(2));
        Assert.Equal(-1, cells.PositionOf(42));
    }
}

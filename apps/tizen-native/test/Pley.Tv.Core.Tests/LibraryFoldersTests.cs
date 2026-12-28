using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json;
using Pley.Tv.Core.Api;
using Pley.Tv.Core.Ui;
using Xunit;
using static Pley.Tv.Core.Tests.LibraryKit;

namespace Pley.Tv.Core.Tests;

/// <summary>
/// A mixed library's page: its category, its tabs, its folders and its playlists. The web TV app's
/// fixture (packages/tv/test/fixtures/library.json) pins what both Samsung apps share; the rest is
/// the Android app's LibraryFoldersTest and LibraryViewModelTest.
/// </summary>
public class LibraryFoldersTests
{
    static readonly LibraryFolder Nature = new LibraryFolder("Nature", "0/Nature");
    static readonly LibraryFolder Oceans = new LibraryFolder("Oceans", "0/Nature/Oceans");
    static readonly JsonElement Fixture = Fixtures.Load("library");

    readonly FakeLibraries data = new FakeLibraries(Movies, Music, Mixed);
    readonly FakeScheduler scheduler = new FakeScheduler();

    LibraryModel Model(LibraryTab? tab = LibraryTab.Folders) => new LibraryModel(data, Mixed.Id, scheduler, tab);

    static FolderPage Page(IEnumerable<LibraryFolder>? folders = null, IEnumerable<long>? titles = null, bool more = false) => new FolderPage
    {
        Folders = (folders ?? Array.Empty<LibraryFolder>()).ToList(),
        Items = (titles ?? Array.Empty<long>()).Select(id => Movie(id)).ToList(),
        More = more,
    };

    static IEnumerable<long> Ids(int first, int count) => Enumerable.Range(first, count).Select(i => (long)i);

    void Folder(string key, params FolderPage[] pages) => data.Tree[key] = pages.ToList();

    static FolderCells Cells(LibraryModel model) => Assert.IsType<Loadable<FolderCells>.Ready>(model.State.Value.Folders.Cells).Data;

    // ---- the fixture

    static IEnumerable<object[]> Cases(string rule) => Enumerable.Range(0, Fixture.GetProperty(rule).GetArrayLength()).Select(i => new object[] { i });

    public static IEnumerable<object[]> LibraryCases() => Cases("libraries");
    public static IEnumerable<object[]> OpeningCases() => Cases("opening");
    public static IEnumerable<object[]> PagesCases() => Cases("pages");
    public static IEnumerable<object[]> PlacesCases() => Cases("places");

    static string? Text(JsonElement c, string field) => c.TryGetProperty(field, out var v) ? v.GetString() : null;

    static Library LibraryOf(JsonElement c) =>
        new Library { Id = 9, Kind = Text(c, "kind")!, Mixed = c.TryGetProperty("mixed", out var mixed) && mixed.GetBoolean() };

    static LibraryTab? TabOf(string? wire) => wire == null ? null : LibraryParams.TabsFor("mixed").Single(t => LibraryParams.Wire(t) == wire);

    [Theory]
    [MemberData(nameof(LibraryCases))]
    public void Libraries_as_the_fixture_has_them(int i)
    {
        var c = Fixture.GetProperty("libraries")[i];
        var library = LibraryOf(c);
        Assert.Equal(Text(c, "category"), library.Category);
        Assert.Equal(Text(c, "icon"), LibraryText.LibraryIcon(library.Category));
        Assert.Equal(Text(c, "icon"), Rail.Items(new[] { library }).Single(e => e.Slot == RailSlot.Library).Icon);
        Assert.Equal(c.GetProperty("tabs").EnumerateArray().Select(t => t.GetString()), LibraryParams.TabsFor(library.Category).Select(LibraryParams.Wire));
        Assert.Equal(Strings.T("library.tabs." + Text(c, "library_words")), LibraryText.TabLabel(LibraryTab.Library, library.Category));
        foreach (var n in new[] { 1, 12 })
        {
            Assert.Equal(Strings.Count("library.count." + Text(c, "titles"), n), LibraryText.Count(library.Category, n));
            Assert.Equal(Strings.Count("library.count." + Text(c, "titles"), n), LibraryText.LibraryCount(library with { ItemCount = n }));
            Assert.Equal(Strings.Count("library.countOf." + Text(c, "titles"), n, ("shown", 1)), LibraryText.CountOf(library.Category, 1, n));
            if (Text(c, "collection") is { } collection) Assert.Equal(Strings.Count("library.count." + collection, n), LibraryText.CollectionCount(library.Category, n));
        }
    }

    [Theory]
    [MemberData(nameof(OpeningCases))]
    public void The_tab_a_page_shows_as_the_fixture_has_it(int i)
    {
        var c = Fixture.GetProperty("opening")[i];
        var library = LibraryOf(c);
        var source = new FakeLibraries(library);
        source.Kept[library.Id] = new LibraryParams(TabOf(Text(c, "kept"))!.Value).View();
        var model = new LibraryModel(source, new PageKey.Library(library.Id, TabOf(Text(c, "asked"))), scheduler);
        if (TabOf(Text(c, "shown")) is { } shown) model.Select(shown);
        Assert.Equal(Text(c, "opens"), LibraryParams.Wire(model.State.Value.Params.Tab));
        // Content takes focus by itself on the tab the page opened on: never one the library hasn't.
        Assert.Contains(model.State.Value.OpenedOn, model.State.Value.Tabs);
    }

    [Theory]
    [MemberData(nameof(PagesCases))]
    public void A_folders_pages_add_up_as_the_fixture_has_them(int i)
    {
        var c = Fixture.GetProperty("pages")[i];
        // How many folders and titles came before: a page starts `again` of them back.
        int folders = 0, titles = 0;
        Folder("", c.GetProperty("answers").EnumerateArray().Select(a =>
        {
            var again = a.TryGetProperty("again", out var some) ? some.GetInt32() : 0;
            var (firstFolder, firstTitle) = (folders - Math.Max(again - titles, 0), titles - Math.Min(again, titles));
            folders = firstFolder + a.GetProperty("folders").GetInt32();
            titles = firstTitle + a.GetProperty("items").GetInt32();
            return Page(Ids(firstFolder, folders - firstFolder).Select(n => new LibraryFolder($"Folder {n}", $"0/{n}")), Ids(firstTitle + 1, titles - firstTitle),
                a.GetProperty("more").GetBoolean());
        }).ToArray());
        var model = Model();
        // To the end, then once more: nothing further is asked for.
        for (var page = 0; page <= c.GetProperty("answers").GetArrayLength(); page++) model.ShowingFolder(Math.Max(0, Cells(model).Size - 1));
        var cells = Cells(model);
        Assert.Equal(c.GetProperty("asked").EnumerateArray().Select(a => ("", a.GetInt32())), data.FoldersAsked);
        Assert.Equal((c.GetProperty("folders").GetInt32(), c.GetProperty("items").GetInt32(), c.GetProperty("more").GetBoolean()),
            (cells.Folders.Count, cells.Titles.Total, cells.More));
    }

    [Theory]
    [MemberData(nameof(PlacesCases))]
    public void Folders_open_and_go_up_as_the_fixture_has_them(int i)
    {
        var c = Fixture.GetProperty("places")[i];
        foreach (var listed in c.GetProperty("tree").EnumerateObject())
            Folder(listed.Name, Page(listed.Value.EnumerateArray().Select(f => new LibraryFolder(Text(f, "name")!, Text(f, "key")!))));
        var model = Model();
        foreach (var step in c.GetProperty("steps").EnumerateArray())
        {
            if (Text(step, "open") is { } key) model.OpenFolder(Cells(model).Folders.Single(f => f.Key == key));
            else Assert.Equal(step.GetProperty("taken").GetBoolean(), model.FolderUp());
            var trail = model.State.Value.Folders.Trail;
            Assert.Equal((Text(step, "folder"), Text(step, "place"), step.GetProperty("lands").GetInt32()), (trail.Key ?? "", trail.Path, Cells(model).Landing(trail)));
        }
    }

    // ---- where the tab is

    [Fact]
    public void A_folder_opens_in_the_one_it_is_in_and_goes_up_to_it()
    {
        Assert.True(FolderTrail.Start.Top);
        Assert.Null(FolderTrail.Start.Key);
        Assert.Null(FolderTrail.Start.Up());
        var inside = FolderTrail.Start.Into(Nature).Into(Oceans);
        Assert.Equal(("0/Nature/Oceans", null, "Nature / Oceans"), (inside.Key, inside.From, inside.Path));
        var up = inside.Up()!;
        Assert.Equal(("0/Nature", "0/Nature/Oceans"), (up.Key, up.From));
        Assert.Equal((null, "0/Nature"), (up.Up()!.Key, up.Up()!.From));
        // Opened again after going up, a folder starts at its own top.
        Assert.Null(up.Into(Oceans).From);
    }

    [Fact]
    public void Folders_come_before_titles()
    {
        Folder("", Page(new[] { Nature, Oceans }, Ids(1, 3)));
        var cells = Cells(Model());
        Assert.Equal(5, cells.Size);
        Assert.Equal(new[] { Nature, Oceans, null, null, null, null }, Enumerable.Range(0, 6).Select(cells.FolderAt));
        Assert.Equal(new long?[] { null, null, 1, 2, 3, null }, Enumerable.Range(0, 6).Select(p => cells.TitleAt(p)?.Id));
        // A folder gone meanwhile: the first cell.
        Assert.Equal(0, cells.Landing(new FolderTrail(Array.Empty<LibraryFolder>(), "0/Gone")));
    }

    [Fact]
    public void Wells_fill_the_last_row_while_more_is_to_come_and_Retry_ends_it_when_it_does_not()
    {
        Assert.Null(new FoldersView().Positions(7));
        FoldersView View(int titles, bool more, bool failed = false)
        {
            Folder("", Page(new[] { Nature }, Ids(1, titles), more: more));
            return new FoldersView(FolderTrail.Start, new Loadable<FolderCells>.Ready(Cells(Model()) with { More = more }), failed);
        }
        Assert.Equal(6, View(5, more: false).Positions(7));
        Assert.Equal(7, View(5, more: true).Positions(7));
        // A full last row: another of wells, so that more to come shows.
        Assert.Equal(14, View(6, more: true).Positions(7));
        var failed = View(6, more: true, failed: true);
        Assert.Equal(8, failed.Positions(7));
        Assert.Equal(new[] { false, true, false }, new[] { 6, 7, 8 }.Select(failed.RetryAt));
        Assert.False(View(6, more: true).RetryAt(7));
    }

    [Fact]
    public void The_next_page_is_wanted_near_the_end_of_those_read()
    {
        Folder("", Page(new[] { Nature }, Ids(1, 199), more: true), Page(titles: Ids(200, 30)));
        var model = Model();
        model.ShowingFolder(159);
        Assert.Equal(200, Cells(model).Size);
        model.ShowingFolder(160);
        Assert.Equal((230, false), (Cells(model).Size, Cells(model).More));
        Assert.Equal(new[] { ("", 0), ("", 200) }, data.FoldersAsked);
    }

    // ---- the page

    [Fact]
    public void Only_a_mixed_library_is_asked_for_folders_and_playlists()
    {
        data.Kept[Movies.Id] = "tab=folders";
        var model = new LibraryModel(data, Movies.Id, scheduler);
        Assert.Equal((LibraryTab.Library, LibraryTab.Library), (model.State.Value.Params.Tab, model.State.Value.OpenedOn));
        // Not known to be mixed yet, nor once it is until its tab shows.
        data.Libraries.Value = null;
        var mixed = Model();
        Assert.Equal(LibraryParams.TabsFor("mixed"), mixed.State.Value.Tabs);
        Assert.Empty(data.FoldersAsked);
        data.Libraries.Value = new[] { Mixed };
        Assert.Single(data.FoldersAsked);
        Assert.Empty(data.PlaylistAsks);
    }

    [Fact]
    public void A_folder_pressed_twice_opens_once()
    {
        Folder("", Page(new[] { Nature }));
        Folder(Nature.Key, Page(new[] { Oceans }));
        var model = Model();
        data.HoldingFolders = true;
        model.OpenFolder(Nature);
        Assert.IsType<Loadable<FolderCells>.Loading>(model.State.Value.Folders.Cells);
        model.OpenFolder(Nature);
        data.ReleaseFolders();
        Assert.Equal("Nature", model.State.Value.Folders.Trail.Path);
        Assert.Equal(new[] { Oceans }, Cells(model).Folders);
    }

    [Fact]
    public void Back_goes_up_only_on_the_folders_tab()
    {
        Folder("", Page(new[] { Nature }));
        var model = Model();
        Assert.False(model.State.Value.BackGoesUp);
        model.OpenFolder(Nature);
        Assert.True(model.State.Value.BackGoesUp);
        model.Select(LibraryTab.Collections);
        Assert.False(model.State.Value.BackGoesUp);
        Assert.False(model.FolderUp());
        // The folder is as it was left; how the library opens next time names no folder.
        model.Select(LibraryTab.Folders);
        Assert.Equal(Nature.Key, model.State.Value.Folders.Trail.Key);
        Assert.Equal("tab=folders", data.Kept[Mixed.Id]);
        Assert.True(model.FolderUp());
        Assert.False(model.FolderUp());
    }

    [Fact]
    public void Going_up_shows_the_folder_at_once_and_asks_again_only_when_the_library_changed()
    {
        Folder("", Page(new[] { Nature }));
        Folder(Nature.Key, Page(new[] { Oceans }));
        var model = Model();
        model.OpenFolder(Nature);
        model.FolderUp();
        Assert.Equal(2, data.FoldersAsked.Count);

        model.OpenFolder(Nature);
        data.FoldersAsked.Clear();
        data.Changed();
        // The folder shown is read again; the one above, when it shows.
        Assert.Equal(new[] { (Nature.Key, 0) }, data.FoldersAsked);
        Folder("", Page(new[] { new LibraryFolder("Arctic", "0/Arctic"), Nature }));
        data.HoldingFolders = true;
        model.FolderUp();
        Assert.Equal(new[] { Nature }, Cells(model).Folders);
        data.ReleaseFolders();
        Assert.Equal(1, Cells(model).Landing(model.State.Value.Folders.Trail));
    }

    [Fact]
    public void A_library_that_changed_is_read_again_as_far_as_it_was_read()
    {
        Folder("", Page(titles: Ids(1, 200), more: true), Page(titles: Ids(201, 200), more: true), Page(titles: Ids(401, 9)));
        var model = Model();
        model.ShowingFolder(199);
        Assert.Equal(400, Cells(model).Size);
        data.FoldersAsked.Clear();
        data.HoldingFolders = true;
        data.Changed();
        // What shows stays until all of it is here.
        Assert.Equal(400, Cells(model).Size);
        data.ReleaseFolders();
        Assert.Equal(400, Cells(model).Size);
        Assert.Equal(new[] { ("", 0), ("", 200) }, data.FoldersAsked);
    }

    [Fact]
    public void A_page_on_its_way_as_the_library_changes_is_read_with_the_rest()
    {
        Folder("", Page(titles: Ids(1, 200), more: true), Page(titles: Ids(201, 30)));
        var model = Model();
        data.HoldingFolders = true;
        model.ShowingFolder(199);
        data.Changed();
        data.ReleaseFolders();
        Assert.Equal((230, false), (Cells(model).Size, Cells(model).More));
    }

    [Fact]
    public void Pages_whose_list_moved_between_them_hold_nothing_twice()
    {
        var first = Page(new[] { Nature }, Ids(1, 3), more: true);
        var read = FolderListing.Joined(first, Page(new[] { Nature, Oceans }, Ids(3, 2), more: true));
        Assert.Equal(new[] { Nature, Oceans }, read.Folders);
        Assert.Equal(Ids(1, 4), read.Items.Select(i => i.Id));
        Assert.True(read.More);
        Assert.False(FolderListing.Joined(read, Page(titles: Ids(4, 1), more: true)).More);
    }

    [Fact]
    public void A_page_that_does_not_come_waits_for_retry()
    {
        Folder("", Page(titles: Ids(1, 200), more: true), Page(titles: Ids(201, 30)));
        var model = Model();
        data.FolderFailure = new InvalidOperationException("no page");
        model.ShowingFolder(199);
        Assert.True(model.State.Value.Folders.MoreFailed);
        Assert.Equal(200, Cells(model).Size);
        Assert.Null(LibraryText.FoldersMessage(model.State.Value));
        // Not asked for again at each move.
        model.ShowingFolder(198);
        Assert.Equal(2, data.FoldersAsked.Count);
        data.FolderFailure = null;
        model.MoreOfFolder();
        Assert.False(model.State.Value.Folders.MoreFailed);
        Assert.Equal(230, Cells(model).Size);
    }

    [Fact]
    public void A_folder_that_fails_or_has_nothing_says_so()
    {
        data.FolderFailure = new InvalidOperationException("no folder");
        var model = Model();
        var message = LibraryText.FoldersMessage(model.State.Value)!;
        Assert.Equal(("Couldn't load this library", "Retry"), (message.Title, message.ActionLabel));
        data.FolderFailure = null;
        Folder("", Page(new[] { Nature }));
        model.Retry();
        Assert.Null(LibraryText.FoldersMessage(model.State.Value));
        model.OpenFolder(Nature);
        Assert.Equal("Nothing to play here", LibraryText.FoldersMessage(model.State.Value)!.Title);
        Folder("", Page());
        Assert.Equal("This library is empty", LibraryText.FoldersMessage(Model().State.Value)!.Title);
    }

    [Fact]
    public void A_library_no_longer_mixed_leaves_its_folders()
    {
        Folder("", Page(new[] { Nature }));
        var model = Model();
        model.OpenFolder(Nature);
        data.Libraries.Value = new[] { Mixed with { Mixed = false } };
        Assert.Equal(LibraryTab.Library, model.State.Value.Params.Tab);
        Assert.False(model.State.Value.BackGoesUp);
        data.FoldersAsked.Clear();
        data.Changed();
        Assert.Empty(data.FoldersAsked);
    }

    [Fact]
    public void Playlists_are_the_librarys_and_follow_changes()
    {
        data.PlaylistsAnswer = new[] { new Playlist { Id = 4, Title = "Rainy Sunday", Kind = "video", ItemCount = 2 } };
        var model = Model(LibraryTab.Playlists);
        Assert.Equal("Rainy Sunday", Assert.Single(model.State.Value.Playlists.Value!).Title);
        Assert.Null(LibraryText.PlaylistsMessage(model.State.Value));
        data.PlaylistsAnswer = Array.Empty<Playlist>();
        data.PlaylistChanged();
        Assert.Equal(new[] { Mixed.Id, Mixed.Id }, data.PlaylistAsks);
        var none = LibraryText.PlaylistsMessage(model.State.Value)!;
        Assert.Equal(("No playlists yet", "Add a movie or episode from this library to a playlist to see it here.", null), (none.Title, none.Body, none.ActionLabel));
        data.PlaylistsAnswer = null;
        var failed = LibraryText.PlaylistsMessage(Model(LibraryTab.Playlists).State.Value)!;
        Assert.Equal(("Couldn't load your playlists", "Retry"), (failed.Title, failed.ActionLabel));
    }

    [Fact]
    public void A_mixed_library_has_the_movies_words_for_no_collections()
    {
        data.SetCollections(Mixed.Id);
        var message = LibraryText.CollectionsMessage(Model(LibraryTab.Collections).State.Value)!;
        Assert.Equal(LibraryText.CollectionsEmptyMovies, message.Body);
        Assert.Equal(new[] { "Folders", "Recommended", "Movies and shows", "Collections", "Playlists" },
            Model().State.Value.Tabs.Select(t => LibraryText.TabLabel(t, Mixed.Category)));
    }
}

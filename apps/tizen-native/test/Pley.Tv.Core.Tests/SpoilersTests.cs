using System;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Xml.Linq;
using Pley.Tv.Core.Api;
using Pley.Tv.Core.Ui;
using Xunit;
using static Pley.Tv.Core.Tests.ItemKit;

namespace Pley.Tv.Core.Tests;

/// <summary>
/// A title whose spoilers are hidden, as the web and the web TV app show it: the shh mark on a
/// show's tiles, after their quality badges, and "Spoilers hidden" after the quality badges of
/// its pages.
/// </summary>
[Collection(LanguageShown.Name)]
public sealed class SpoilersTests : IDisposable
{
    public void Dispose() => Strings.Reset();

    static readonly CultureInfo Us = new CultureInfo("en-US");

    static ItemSummary Show(bool hidden = true) =>
        new ItemSummary { Id = 10, LibraryId = 2, Kind = "show", Title = "Driftline", ChildCount = 3, LeafCount = 24, SpoilersHidden = hidden };

    static ItemPage Page(ItemDetail detail) => ItemPages.Page(new PageInput(detail, Origin) { Culture = Us });

    [Fact]
    public void Items_say_whether_their_spoilers_are_hidden_and_an_older_servers_dont()
    {
        Assert.True(JsonSerializer.Deserialize<ItemSummary>("""{"id":10,"kind":"show","title":"Driftline","spoilers_hidden":true}""", ApiJson.Options)!.SpoilersHidden);
        Assert.True(JsonSerializer.Deserialize<ItemDetail>("""{"id":21,"kind":"episode","title":"Episode 5","spoilers_hidden":true,"files":[]}""", ApiJson.Options)!.SpoilersHidden);
        // The server leaves the key out when they aren't.
        Assert.False(JsonSerializer.Deserialize<ItemSummary>("""{"id":10,"kind":"show","title":"Driftline"}""", ApiJson.Options)!.SpoilersHidden);
    }

    [Fact]
    public void A_shows_tiles_have_the_mark_and_only_a_shows_do()
    {
        Assert.True(TileModel.Of(Show(), TileKind.Poster, Origin).SpoilersHidden);
        Assert.False(TileModel.Of(Show(hidden: false), TileKind.Poster, Origin).SpoilersHidden);
        // Its seasons and episodes carry it too, and look it already; a movie hidden while new isn't marked.
        foreach (var (kind, tile) in new[] { ("season", TileKind.Poster), ("episode", TileKind.Episode), ("movie", TileKind.Poster) })
            Assert.False(TileModel.Of(Show() with { Kind = kind }, tile, Origin).SpoilersHidden);
        // A grid's tile with its quality badges keeps it, after them.
        var graded = TileModel.Of(Show() with { Media = new MediaSummary { Width = 3840, Height = 2160 } }, TileKind.LibraryGrid, Origin, badges: true);
        Assert.Equal(new[] { "4K" }, graded.Badges);
        Assert.True(graded.SpoilersHidden);
    }

    [Fact]
    public void A_screen_reader_hears_the_mark()
    {
        Assert.Equal("Driftline, 3 seasons, 24 unwatched, Spoilers hidden", Format.TileDescription(Show()));
        Assert.Equal("Driftline, 3 seasons, 24 unwatched", Format.TileDescription(Show(hidden: false)));
        Assert.DoesNotContain("Spoilers", Format.TileDescription(Show() with { Kind = "season" }));
    }

    [Fact]
    public void A_movies_or_episodes_page_says_so_after_its_quality_badges()
    {
        Assert.Equal(new MetaPart.Badges(new[] { "4K", "7.1" }, Spoilers: true), Page(Movie() with { SpoilersHidden = true }).Meta.Last());
        var episode = Movie() with { Kind = "episode", Index = 5, ParentIndex = 2, SpoilersHidden = true };
        Assert.Equal(new MetaPart.Badges(new[] { "4K", "7.1" }, Spoilers: true), Page(episode).Meta.Last());
        Assert.NotEqual(new MetaPart.Badges(new[] { "4K", "7.1" }), Page(Movie() with { SpoilersHidden = true }).Meta.Last());
        Assert.Equal(new MetaPart.Badges(new[] { "4K", "7.1" }), Page(Movie()).Meta.Last());
    }

    [Fact]
    public void A_shows_or_seasons_page_says_so_where_its_quality_badges_would_be()
    {
        var show = new ItemDetail { Id = 10, LibraryId = 2, Kind = "show", Title = "Driftline", ChildCount = 3, Year = 2021, ContentRating = "TV-14", SpoilersHidden = true };
        Assert.Equal(
            new MetaPart[] { new MetaPart.Text("3 seasons"), new MetaPart.Text("2021"), new MetaPart.ContentRating("TV-14"), new MetaPart.Badges(Array.Empty<string>(), Spoilers: true) },
            Page(show).Meta);
        var season = new ItemDetail { Id = 30, LibraryId = 2, Kind = "season", Title = "Season 1", Index = 1, LeafCount = 8, SpoilersHidden = true };
        Assert.Equal(new MetaPart.Badges(Array.Empty<string>(), Spoilers: true), Page(season).Meta.Last());
        Assert.DoesNotContain(Page(show with { SpoilersHidden = false }).Meta, p => p is MetaPart.Badges);
    }

    [Fact]
    public void Says_it_in_the_language_shown()
    {
        Assert.Equal("Spoilers hidden", Format.SpoilersHidden);
        Strings.Use("fr");
        Assert.Equal("Spoilers masqués", Format.SpoilersHidden);
        Strings.Use("es");
        Assert.Equal("Spoilers ocultos", Format.SpoilersHidden);
        Strings.Use("zh-CN");
        Assert.Equal("已隐藏剧透", Format.SpoilersHidden);
        Strings.Use("zh-TW");
        Assert.Equal("已隱藏劇透", Format.SpoilersHidden);
    }

    /// <summary>The app draws the mark from shared/res/shush.svg: the web TV app's paths, white, stroked 2 on Lucide's grid.</summary>
    [Fact]
    public void The_marks_svg_is_the_web_TV_apps_drawing()
    {
        var svg = XDocument.Load(Path.Combine(AppContext.BaseDirectory, "res", "shush.svg")).Root!;
        Assert.Equal("0 0 24 24", (string?)svg.Attribute("viewBox"));
        Assert.Equal(("none", "#ffffff", "2", "round", "round"),
            ((string?)svg.Attribute("fill"), (string?)svg.Attribute("stroke"), (string?)svg.Attribute("stroke-width"), (string?)svg.Attribute("stroke-linecap"), (string?)svg.Attribute("stroke-linejoin")));
        var drawn = svg.Descendants().Where(e => e.Name.LocalName == "path").Select(e => (string?)e.Attribute("d")).ToList();
        var source = System.IO.File.ReadAllText(Path.Combine(AppContext.BaseDirectory, "tv", "icons.tsx"));
        var shush = Regex.Match(source, @"const Shush: IconNode = \[(.*?)\n\];", RegexOptions.Singleline);
        Assert.True(shush.Success, "icons.tsx has no Shush");
        var web = Regex.Matches(shush.Groups[1].Value, "d: \"([^\"]+)\"").Select(m => (string?)m.Groups[1].Value).ToList();
        Assert.Equal(5, web.Count);
        Assert.Equal(web, drawn);
    }
}

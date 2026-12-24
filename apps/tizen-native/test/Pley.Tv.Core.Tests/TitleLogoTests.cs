using System.Collections.Generic;
using System.Linq;
using System.Text.Json;
using Pley.Tv.Core.Api;
using Pley.Tv.Core.Ui;
using Xunit;

namespace Pley.Tv.Core.Tests;

/// <summary>A title's logo: its size, its address and how it comes in, as the Samsung web app's are (packages/tv/test/fixtures/title-logo.json).</summary>
public class TitleLogoTests
{
    static IEnumerable<object[]> Indexes(string rule) =>
        Enumerable.Range(0, Fixtures.Load("title-logo").GetProperty(rule).GetArrayLength()).Select(i => new object[] { i });

    public static IEnumerable<object[]> BoxCases() => Indexes("box");
    public static IEnumerable<object[]> AddressCases() => Indexes("address");
    public static IEnumerable<object[]> ArrivalCases() => Indexes("arrival");

    static double? Aspect(JsonElement c) => c.GetProperty("aspect").ValueKind == JsonValueKind.Null ? null : c.GetProperty("aspect").GetDouble();

    [Theory]
    [MemberData(nameof(BoxCases))]
    public void A_logo_is_sized_as_the_shared_fixture_has_it(int i)
    {
        var c = Fixtures.Load("title-logo").GetProperty("box")[i];
        var name = c.GetProperty("name").GetString();
        var max = c.GetProperty("max");
        var (w, h) = TitleLogo.Box(Aspect(c), max[0].GetDouble(), max[1].GetDouble());
        var expected = c.GetProperty("out");
        Assert.Equal((name, expected[0].GetInt32(), expected[1].GetInt32()), (name, w, h));
        Assert.Equal((name, c.GetProperty("ask").GetInt32()), (name, TitleLogo.AskWidth(Aspect(c), max[0].GetDouble(), max[1].GetDouble())));
    }

    [Theory]
    [MemberData(nameof(AddressCases))]
    public void A_logo_is_asked_for_as_the_shared_fixture_has_it(int i)
    {
        var c = Fixtures.Load("title-logo").GetProperty("address")[i];
        Assert.Equal(c.GetProperty("out").GetString(), TitleLogo.Address(c.GetProperty("logo_url").GetString()!, c.GetProperty("px").GetInt32(), c.GetProperty("dark").GetBoolean()));
    }

    [Theory]
    [MemberData(nameof(ArrivalCases))]
    public void A_logo_comes_in_as_the_shared_fixture_has_it(int i)
    {
        var c = Fixtures.Load("title-logo").GetProperty("arrival")[i];
        var name = c.GetProperty("name").GetString();
        var (fadeMs, fromText) = TitleLogo.Arrival(c.GetProperty("cached").GetBoolean(), c.GetProperty("ms").GetInt64(), c.GetProperty("reduced").GetBoolean());
        var expected = c.GetProperty("out");
        Assert.Equal((name, expected.GetProperty("fade_ms").GetInt32(), expected.GetProperty("from_text").GetBoolean()), (name, fadeMs, fromText));
    }

    [Fact]
    public void The_heroes_ask_for_the_logo_on_the_server_at_their_width()
    {
        var item = new ItemSummary { Id = 5, Kind = "show", LogoUrl = "/api/items/5/images/logo?v=2", LogoAspect = 3.2 };
        Assert.Equal("http://192.168.1.20:7539/api/items/5/images/logo?v=2&w=480&on=dark", TitleLogo.HeroAddress(item, "http://192.168.1.20:7539", 2f, dark: true));
        // Not measured yet: the box's whole width.
        Assert.Equal("http://192.168.1.20:7539/api/items/5/images/logo?v=2&w=960&on=light", TitleLogo.HeroAddress(item with { LogoAspect = null }, "http://192.168.1.20:7539", 2f, dark: false));
        Assert.Null(TitleLogo.HeroAddress(item with { LogoUrl = null }, "http://192.168.1.20:7539", 2f, dark: true));
    }

    [Fact]
    public void The_logo_comes_from_the_server_s_json()
    {
        var item = JsonSerializer.Deserialize<ItemSummary>("{\"id\":5,\"library_id\":1,\"kind\":\"show\",\"title\":\"Overgrowth\",\"sort_title\":\"Overgrowth\",\"added_at\":0,\"user_state\":{},\"logo_url\":\"/api/items/5/images/logo?v=2\",\"logo_aspect\":3.2}", ApiJson.Options);
        Assert.Equal("/api/items/5/images/logo?v=2", item!.LogoUrl);
        Assert.Equal((double?)3.2, item.LogoAspect);
    }
}

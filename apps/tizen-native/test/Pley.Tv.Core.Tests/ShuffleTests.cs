using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json;
using Pley.Tv.Core.Player;
using Pley.Tv.Core.Ui;
using Xunit;

namespace Pley.Tv.Core.Tests;

/// <summary>
/// A show's or a season's episodes shuffled, as the Samsung web app shuffles them
/// (packages/tv/test/fixtures/shuffle.json): where Shuffle is offered, what plays after each
/// episode, and the queue Shuffle turned on in the player makes.
/// </summary>
public class ShuffleTests
{
    static JsonElement Case(string rule, int i) => Fixtures.Load("shuffle").GetProperty(rule)[i];

    static IEnumerable<object[]> Indexes(string rule) =>
        Enumerable.Range(0, Fixtures.Load("shuffle").GetProperty(rule).GetArrayLength()).Select(i => new object[] { i });

    public static IEnumerable<object[]> OfferedCases() => Indexes("offered");
    public static IEnumerable<object[]> NextCases() => Indexes("next");
    public static IEnumerable<object[]> InPlayerCases() => Indexes("in_player");
    public static IEnumerable<object[]> TurnedOnCases() => Indexes("turned_on");

    static long? Long(JsonElement e) => e.ValueKind == JsonValueKind.Null ? null : e.GetInt64();

    static long[] Ids(JsonElement e) => e.EnumerateArray().Select(i => i.GetInt64()).ToArray();

    [Theory]
    [MemberData(nameof(OfferedCases))]
    public void A_page_offers_Shuffle_as_the_shared_fixture_says(int i)
    {
        var c = Case("offered", i);
        var input = c.GetProperty("in");
        var leaves = input.GetProperty("leaf_count");
        var offered = ItemPages.OffersShuffle(input.GetProperty("kind").GetString()!, leaves.ValueKind == JsonValueKind.Null ? null : leaves.GetInt32());
        Fixtures.SameFields(input, new Dictionary<string, object?> { ["shuffle"] = offered }, c.GetProperty("out"));
    }

    [Theory]
    [MemberData(nameof(NextCases))]
    public void Each_episode_plays_once_in_the_shuffles_order(int i)
    {
        var c = Case("next", i);
        var input = c.GetProperty("in");
        var next = NextUp.NextIdIn(Ids(input.GetProperty("ids")), input.GetProperty("item_id").GetInt64());
        Fixtures.SameFields(input, new Dictionary<string, object?> { ["next"] = next }, c.GetProperty("out"));
    }

    [Theory]
    [MemberData(nameof(InPlayerCases))]
    public void The_player_offers_Shuffle_as_the_shared_fixture_says(int i)
    {
        var c = Case("in_player", i);
        var input = c.GetProperty("in");
        PlayQueue? queue = input.GetProperty("queue").GetString() switch
        {
            null => null,
            "shuffle" => new PlayQueue.Shuffle(2, new long[] { 1, 2 }),
            "playlist" => new PlayQueue.Playlist(4),
            "collection" => new PlayQueue.Collection(5),
            var other => throw new ArgumentException(other),
        };
        var offered = NextUp.CanShuffle(input.GetProperty("kind").GetString(), Long(input.GetProperty("show_id")), queue);
        Fixtures.SameFields(input, new Dictionary<string, object?> { ["shuffle"] = offered }, c.GetProperty("out"));
    }

    [Theory]
    [MemberData(nameof(TurnedOnCases))]
    public void Shuffle_turned_on_plays_the_episode_on_then_the_others_in_the_servers_order(int i)
    {
        var c = Case("turned_on", i);
        var input = c.GetProperty("in");
        var queue = NextUp.ShuffleFrom(input.GetProperty("show_id").GetInt64(), input.GetProperty("episode_id").GetInt64(), Ids(input.GetProperty("shuffled")));
        var written = queue == null ? null : new Dictionary<string, object?> { ["id"] = queue.Id, ["ids"] = queue.EpisodeIds };
        Fixtures.SameFields(input, new Dictionary<string, object?> { ["queue"] = written }, c.GetProperty("out"));
    }
}

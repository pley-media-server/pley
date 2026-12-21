using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json;
using System.Threading.Tasks;
using Pley.Tv.Core.Auth;
using Pley.Tv.Core.Net;
using Xunit;

namespace Pley.Tv.Core.Tests;

/// <summary>
/// The server's other addresses (docs/API.md, "The server's other addresses"): which are kept,
/// the order they are tried in (fixtures/other-addresses.json, as the other apps answer it), and
/// the server moving to one that proves it is the one signed in to.
/// </summary>
public class OtherAddressesTests
{
    public static IEnumerable<object[]> OnTailnetCases => Fixtures.Cases("other-addresses", "onTailnet");

    public static IEnumerable<object[]> KeepCases =>
        Fixtures.Load("other-addresses").GetProperty("keep").EnumerateArray()
            .Select(c => new object[] { c.GetProperty("saved").GetString()!, c.GetProperty("answer").GetRawText(), c.GetProperty("out").GetRawText() });

    public static IEnumerable<object[]> TryOrderCases =>
        Fixtures.Load("other-addresses").GetProperty("tryOrder").EnumerateArray()
            .Select(c => new object[] { c.GetProperty("failed").GetString()!, c.GetProperty("kept").GetRawText(), c.GetProperty("out").GetRawText() });

    public static IEnumerable<object[]> MayMoveCases =>
        Fixtures.Load("other-addresses").GetProperty("mayMove").EnumerateArray()
            .Select(c => new object[] { c.GetProperty("to").GetString()!, c.GetProperty("out").GetRawText() });

    [Theory, MemberData(nameof(MayMoveCases))]
    public void MayMove(string to, string expected) =>
        Assert.Equal(Fixtures.Normalize(expected), Fixtures.Json(Addresses.MayMove(to)));

    [Theory, MemberData(nameof(OnTailnetCases))]
    public void OnTailnet(string input, string expected) =>
        Assert.Equal(Fixtures.Normalize(expected), Fixtures.Json(Addresses.OnTailnet(input)));

    [Theory, MemberData(nameof(KeepCases))]
    public void Keep(string saved, string answer, string expected)
    {
        using var doc = JsonDocument.Parse(answer);
        Assert.Equal(Fixtures.Normalize(expected), Fixtures.Json(Addresses.Keep(saved, doc.RootElement)));
    }

    [Fact]
    public void Keeps_none_of_no_answer() => Assert.Empty(Addresses.Keep("http://192.168.1.20:7539", null));

    [Theory, MemberData(nameof(TryOrderCases))]
    public void TryOrder(string failed, string kept, string expected) =>
        Assert.Equal(Fixtures.Normalize(expected), Fixtures.Json(Addresses.TryOrder(failed, JsonSerializer.Deserialize<List<string>>(kept)!)));

    // What is kept for a server follows it to its new address; another server's, and the tokens, stay.
    [Theory]
    [InlineData("pley.household.http://nas:7539", "pley.household.http://100.64.0.1:7539")]
    [InlineData("pley.home.http://nas:7539.3", "pley.home.http://100.64.0.1:7539.3")]
    [InlineData("pley.libraryView.http://nas:7539.3.12", "pley.libraryView.http://100.64.0.1:7539.3.12")]
    [InlineData("pley.discover.trending.http://nas:7539.3", "pley.discover.trending.http://100.64.0.1:7539.3")]
    [InlineData("pley.home.http://nas:75390.3", null)]
    [InlineData("pley.home.http://nas:7539.lan.3", null)]
    [InlineData("pley.tokens.http://nas:7539", null)]
    [InlineData("pley.server", null)]
    [InlineData("pley.settings", null)]
    public void Moves_what_is_kept_for_the_server(string key, string? expected) =>
        Assert.Equal(expected, AppState.MovedKey(key, "http://nas:7539", "http://100.64.0.1:7539"));

    // ---- the server moving

    const string Home = "http://192.168.1.20:7539";
    const string Serve = "https://nas.tail1234.ts.net";
    const string Tailnet = "http://100.101.102.103:7539";
    const string Id = "0123456789abcdef0123456789abcdef01234567";
    const string Key = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE";
    static readonly ServerProof Proof = new ServerProof(Id, "17", Key);

    /// <summary>
    /// A TV signed in to the server at <see cref="Home"/>, whose server tells its addresses
    /// <see cref="Serve"/> and <see cref="Tailnet"/>. At <see cref="Serve"/> answers a device that
    /// can't prove it is the server (it passes the challenge on to the home address).
    /// </summary>
    sealed class Rig
    {
        public readonly MemoryKeyValue Store = new MemoryKeyValue();
        public readonly FakeScheduler Scheduler = new FakeScheduler();
        public readonly ConcurrentQueue<HttpRequest> Asked = new ConcurrentQueue<HttpRequest>();
        /// <summary>The home address gets no answer.</summary>
        public bool HomeDown;
        /// <summary>The tailnet address answers as the server.</summary>
        public bool TailnetUp = true;
        /// <summary>What the home address answers, but proofs; null: as the server.</summary>
        public int? HomeStatus;
        public readonly AppState State;

        public Rig()
        {
            State = new AppState(new AppPlatform("tizen", "client", Store) { Version = "0.1.0" }, Transport,
                (_, _, _, _, _) => Task.FromResult(new Api.EventEnd(0, false)), Scheduler);
            State.RememberServer(Home, "Den");
            State.Use(Home);
            State.TokenStore!.Install(new StoredTokens(Home, "pley_at_a", "pley_rt_b", Scheduler.Now + 3_600_000, "library play",
                Home + "/api/oauth/token", Home + "/api/oauth/revoke", Proof), "library play").Wait();
        }

        static HttpResponse Json(int status, object? body) =>
            new HttpResponse(status, name => name.Equals("Content-Type", StringComparison.OrdinalIgnoreCase) ? "application/json" : null, JsonSerializer.Serialize(body));

        static string ProofFor(string address, string challenge) => ServerProofs.Proof(ServerProofs.KeyOf(Key)!, Id, address, challenge);

        Task<HttpResponse> Transport(HttpRequest req)
        {
            Asked.Enqueue(req);
            var origin = Addresses.Origin(req.Url)!;
            var path = req.Url.Substring(origin.Length);
            if ((origin == Home && HomeDown) || (origin == Tailnet && !TailnetUp) || (origin != Home && origin != Serve && origin != Tailnet))
                throw new NetworkException(NetworkFailure.NothingAnswers);
            if (path.StartsWith("/api/server?challenge=", StringComparison.Ordinal))
            {
                var challenge = path.Substring("/api/server?challenge=".Length).Split('&')[0];
                // The device at Serve passes the challenge on to the home address: its proof is for that one.
                return Task.FromResult(Json(200, new { id = Id, name = "Den", version = "1", proof = ProofFor(origin == Serve ? Home : origin, challenge) }));
            }
            if (origin == Serve) return Task.FromResult(Json(404, new { error = "not_found" }));
            if (origin == Home && HomeStatus is { } status) return Task.FromResult(Json(status, null));
            return Task.FromResult(path switch
            {
                "/api/server" => Json(200, new { name = "Den", version = "1" }),
                "/api/server/addresses" => Json(200, new
                {
                    server_id = Id,
                    addresses = new[] { new { url = Home, network = "local" }, new { url = Serve, network = "tailscale" }, new { url = Tailnet, network = "tailscale" } },
                }),
                "/.well-known/oauth-authorization-server" => Json(200, new
                {
                    issuer = origin,
                    authorization_endpoint = origin + "/oauth/authorize",
                    token_endpoint = origin + "/api/oauth/token",
                    revocation_endpoint = origin + "/api/oauth/revoke",
                    code_challenge_methods_supported = new[] { "S256" },
                }),
                _ => Json(404, new { error = "not_found" }),
            });
        }

        public IEnumerable<HttpRequest> At(string origin) => Asked.Where(r => Addresses.Origin(r.Url) == origin);
    }

    [Fact]
    public async Task Moves_to_the_first_other_address_that_proves_it_is_the_server()
    {
        var rig = new Rig();
        // At start, with the server at home: its other addresses are kept with it.
        await rig.State.LoadServer();
        Assert.Equal(new[] { Serve, Tailnet }, rig.State.OtherAddresses(Home));
        rig.Store.Set($"pley.household.{Home}", "2");
        rig.Store.Set($"pley.searches.{Home}.3", "[\"q\"]");

        // Away from home: the home address doesn't answer.
        rig.HomeDown = true;
        rig.State.TokenStore!.DoubtServer();
        await rig.State.LoadServer();

        Assert.Equal(Tailnet, rig.State.Server.Value);
        Assert.Equal(Tailnet, rig.State.Api.Value!.Server);
        Assert.Equal(Tailnet, rig.Store.Get("pley.server"));
        // The same sign-in, its endpoints read at the new address.
        var tokens = rig.State.TokenStore!.Load()!;
        Assert.Equal((Tailnet, "pley_at_a", "pley_rt_b", Tailnet + "/api/oauth/token", Tailnet + "/api/oauth/revoke", Proof),
            (tokens.Issuer, tokens.AccessToken, tokens.RefreshToken, tokens.TokenEndpoint, tokens.RevocationEndpoint, tokens.Proof));
        Assert.Null(rig.Store.Get($"pley.tokens.{Home}"));
        // The server's row, with the address it moved from first among its others.
        var row = Assert.Single(rig.State.SavedServers());
        Assert.Equal((Tailnet, "Den"), (row.Url, row.Name));
        Assert.Equal(new[] { Home, Serve }, row.OtherAddresses);
        // What was kept for it follows.
        Assert.Equal("2", rig.Store.Get($"pley.household.{Tailnet}"));
        Assert.Equal("[\"q\"]", rig.Store.Get($"pley.searches.{Tailnet}.3"));
        Assert.Null(rig.Store.Get($"pley.household.{Home}"));
        // The device at the tailnet name was asked for a proof only, and got no token.
        Assert.All(rig.At(Serve), r => Assert.StartsWith(Serve + "/api/server?challenge=", r.Url));
        Assert.Single(rig.At(Serve));
        Assert.DoesNotContain(rig.Asked, r => r.Headers != null && r.Headers.ContainsKey("Authorization") && Addresses.Origin(r.Url) != Tailnet && Addresses.Origin(r.Url) != Home);
        // Each other address had 3 s at most to prove it; the tokens' own proofs after are as ever.
        Assert.All(new[] { rig.At(Serve).First(), rig.At(Tailnet).First() }, r => Assert.Equal((Servers.ElsewhereMs, Servers.ElsewhereMs), (r.ConnectTimeoutMs, r.TimeoutMs)));
        Assert.StartsWith(Tailnet + "/api/server?challenge=", rig.At(Tailnet).First().Url);

        // A start later, on the new address: it stays there while it answers.
        var again = new AppState(new AppPlatform("tizen", "client", rig.Store) { Version = "0.1.0" }, _ => throw new NetworkException(NetworkFailure.NothingAnswers),
            (_, _, _, _, _) => Task.FromResult(new Api.EventEnd(0, false)), rig.Scheduler);
        Assert.Equal(Tailnet, again.Server.Value);
        Assert.True(again.SignedIn);
    }

    [Fact]
    public async Task Stays_when_no_other_address_proves_it()
    {
        var rig = new Rig();
        await rig.State.LoadServer();
        rig.HomeDown = true;
        rig.TailnetUp = false;
        rig.State.TokenStore!.DoubtServer();
        await rig.State.LoadServer();

        Assert.Equal(Home, rig.State.Server.Value);
        Assert.Equal(Home, rig.State.TokenStore!.Load()!.Issuer);
        Assert.Equal(new[] { Serve, Tailnet }, rig.State.OtherAddresses(Home));
        Assert.All(rig.At(Serve), r => Assert.False(r.Headers?.ContainsKey("Authorization") ?? false));
    }

    [Fact]
    public async Task Asks_nothing_of_plain_http_beyond_home_or_another_servers_host()
    {
        var asked = new List<string>();
        Task<HttpResponse> Nothing(HttpRequest req)
        {
            asked.Add(Addresses.Origin(req.Url)!);
            throw new NetworkException(NetworkFailure.NothingAnswers);
        }
        var kept = new[] { "http://203.0.113.7:7539", "http://pley.example.com", "https://pley.example.com", Serve, "http://100.101.102.103:8000", Tailnet };
        // Another saved server on the tailnet address's host, at another port.
        var found = await Servers.Elsewhere(Nothing, Home, kept, new[] { "http://100.101.102.103:7540" }, Proof, n => new byte[n]);
        Assert.Null(found);
        Assert.Equal(new[] { Serve, "https://pley.example.com" }, asked);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task Never_moves_onto_another_servers_host(bool saved)
    {
        var rig = new Rig();
        await rig.State.LoadServer();
        // Another server at the tailnet address: saved on the list, or signed in to.
        if (saved) rig.State.RememberServer(Tailnet, "Attic");
        else rig.Store.Set($"pley.tokens.{Tailnet}", "theirs");
        var before = rig.Asked.Count;
        rig.HomeDown = true;
        rig.State.TokenStore!.DoubtServer();
        await rig.State.LoadServer();

        Assert.Equal(Home, rig.State.Server.Value);
        Assert.Equal(Home, rig.State.TokenStore!.Load()!.Issuer);
        Assert.Equal(saved ? null : "theirs", rig.Store.Get($"pley.tokens.{Tailnet}"));
        Assert.Equal(saved, rig.State.SavedServers().Any(s => (s.Url, s.Name) == (Tailnet, "Attic")));
        Assert.DoesNotContain(rig.Asked.Skip(before), r => Addresses.Origin(r.Url) == Tailnet);
    }

    [Fact]
    public async Task An_error_from_the_saved_address_is_an_answer()
    {
        var rig = new Rig();
        await rig.State.LoadServer();
        var before = rig.Asked.Count;
        // A proxy before the server answers, with an error: the server is out of reach there, not moved.
        rig.HomeStatus = 502;
        await rig.State.LoadServer();
        Assert.DoesNotContain(rig.Asked.Skip(before), r => Addresses.Origin(r.Url) != Home);
        Assert.Equal(Home, rig.State.Server.Value);
    }
}

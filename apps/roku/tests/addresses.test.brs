' The server's other addresses as every app keeps and tries them
' (packages/tv/test/fixtures/other-addresses.json, and the typed addresses
' of addresses.json, which the runner gives as pkg:/fixtures/<name>.json).

function addrTestFixture(name as string) as dynamic
    data = ParseJson(ReadAsciiFile("pkg:/fixtures/" + name))
    if data = invalid then tkFail("the fixture packages/tv/test/fixtures/" + name + " didn't load")
    return data
end function

sub test_addresses_on_the_tailnet_as_the_fixture_has_them()
    fixture = addrTestFixture("other-addresses.json")
    if fixture = invalid then return
    for each c in fixture.onTailnet
        tkEqual(urlOnTailnet(c["in"]), c.out, c["in"])
    end for
end sub

sub test_addresses_kept_as_the_fixture_has_them()
    fixture = addrTestFixture("other-addresses.json")
    if fixture = invalid then return
    for each c in fixture.keep
        tkEqual(addrKeep(c.saved, c.answer), c.out, FormatJson(c.answer))
    end for
end sub

sub test_addresses_tried_in_the_fixtures_order()
    fixture = addrTestFixture("other-addresses.json")
    if fixture = invalid then return
    for each c in fixture.tryOrder
        tkEqual(addrTryOrder(c.failed, c.kept), c.out, c.failed)
    end for
end sub

sub test_addresses_typed_as_the_fixture_tries_them()
    fixture = addrTestFixture("addresses.json")
    if fixture = invalid then return
    for each c in fixture.candidates
        tkEqual(urlCandidates(c["in"]), c.out, c["in"])
    end for
end sub

sub test_addresses_ipv6_heads()
    tkEqual(urlIpv6Head("fd7a:115c:a1e0::1"), [&hFD7A, &h115C, &hA1E0])
    tkEqual(urlIpv6Head("fd7a:115c::1"), [&hFD7A, &h115C, 0])
    tkEqual(urlIpv6Head("::1"), [0, 0, 0])
    tkInvalid(urlIpv6Head("fd7a:115c"))
    tkInvalid(urlIpv6Head("fd7a:zz:a1e0::1"))
    tkFalse(urlOnTailnet("http://[fd7a:115c::a1e0]:7539"), "a1e0 isn't the third group")
end sub

sub test_addresses_moved_to_as_the_fixture_allows()
    fixture = addrTestFixture("other-addresses.json")
    if fixture = invalid then return
    for each c in fixture.mayMove
        tkEqual(addrMayMove(c.to), c.out, c.to)
        ' Nothing at all is sent to an address it may not move to.
        tkEqual(addrFallback("https://gone.example.com", [c.to], []).order.Count() = 1, c.out, c.to)
    end for
    tkFalse(addrMayMove("ftp://192.168.1.20"))
    tkFalse(addrMayMove("not an address"))
end sub

sub test_addresses_plain_http_beyond_the_home_network_is_never_tried()
    fallback = addrFallback("http://192.168.1.20:7539", ["http://203.0.113.9:7539", "http://100.101.102.103:7539", "https://pley.example.com"], [])
    tkEqual(fallback.order, ["http://100.101.102.103:7539", "https://pley.example.com"])
end sub

sub test_addresses_other_servers_kept_on_the_roku()
    tokens = tkRegistrySection()
    tokens.Write(tokensKey("http://192.168.1.20:7539"), "{}")
    tokens.Write(tokensKey("http://10.0.0.9:8096"), "{}")
    servers = [{ url: "http://192.168.1.20:7539", name: "Den", id: "", lastUsed: 100, addresses: [] }, { url: "http://box:7539", name: "Box", id: "", lastUsed: 50, addresses: [] }]
    elsewhere = addrElsewhere("http://192.168.1.20:7539", servers, tokens)
    elsewhere.Sort()
    tkEqual(elsewhere, ["http://10.0.0.9:8096", "http://box:7539"], "the saved servers' and the sign-ins', not the one in use")
end sub

sub test_addresses_never_onto_another_servers_host()
    elsewhere = ["http://box:7539", "https://other.tail1234.ts.net"]
    kept = ["http://box:8096", "https://other.tail1234.ts.net", "http://100.101.102.103:7539", "http://BOX:7540"]
    fallback = addrFallback("http://192.168.1.20:7539", kept, elsewhere)
    tkEqual(fallback.order, ["http://100.101.102.103:7539"], "another port on its host is still its host")
    ' The server in use on its own host is no other server's.
    fallback = addrFallback("http://nas.tail1234.ts.net:7539", ["https://nas.tail1234.ts.net"], ["http://box:7539"])
    tkEqual(fallback.order, ["https://nas.tail1234.ts.net"])

    ' The challenge never reaches it, even where the server would prove itself.
    keys = authTestProofKeys()
    tried = addrTestFallBack("http://192.168.1.20:7539", ["http://10.0.0.5:7539", "https://nas.tail1234.ts.net"], keys, ["https://nas.tail1234.ts.net"])
    tkEqual(tried.action.kind, "none")
    tkEqual(tried.asked.Count(), 1)
    tkEqual(Left(tried.asked[0], 20), "http://10.0.0.5:7539")
end sub

' --- The fall back, with a stand-in for the network ---

' The answer at url, in a network where the saved address and 10.0.0.5
' don't answer, another device answers at 100.101.102.103 (it can't prove
' it holds the key), a proxy at 192.168.1.30 passes the challenge on to the
' server's tailnet address (a proof for another address), and the server
' itself answers at its tailnet name. requests: each url asked, with the
' headers it went with.
function addrTestNetwork(url as string, keys as object) as object
    origin = urlOrigin(url)
    query = Mid(url, Instr(1, url, "?") + 1)
    challenge = ""
    for each pair in query.Split("&")
        if Left(pair, 10) = "challenge=" then challenge = urlDecode(Mid(pair, 11))
    end for
    server = "https://nas.tail1234.ts.net"
    if origin = "http://192.168.1.20:7539" or origin = "http://10.0.0.5:7539" then return { status: -7, body: "" }
    if origin = "http://100.101.102.103:7539"
        other = authKeyBytes("AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI")
        return { status: 200, body: FormatJson({ id: keys.serverId, proof: authProof(other, keys.serverId, origin, challenge) }) }
    end if
    if origin = "http://192.168.1.30:7539"
        return { status: 200, body: FormatJson({ id: keys.serverId, proof: authProof(authKeyBytes(keys.proofKey), keys.serverId, server, challenge) }) }
    end if
    if origin = server
        if Instr(1, url, "/.well-known/oauth-authorization-server") > 0 then return { status: 200, body: authTestMetadata().Replace("http://pley.local:7539", server) }
        return { status: 200, body: FormatJson({ id: keys.serverId, name: "Den", proof: authProof(authKeyBytes(keys.proofKey), keys.serverId, server, challenge) }) }
    end if
    return { status: -6, body: "" }
end function

' Runs a fall back from failed through kept, with elsewhere the other
' servers' addresses (none when invalid): the last action, and the
' addresses asked in turn.
function addrTestFallBack(failed as string, kept as object, keys as object, elsewhere = invalid as dynamic) as object
    if elsewhere = invalid then elsewhere = []
    fallback = addrFallback(failed, kept, elsewhere)
    asked = []
    action = addrFallbackNext(fallback, "AAECAwQFBgcICQoLDA0ODw", keys.proofId)
    n = 0
    while action.kind = "prove" or action.kind = "metadata"
        asked.Push(action.url)
        answer = addrTestNetwork(action.url, keys)
        n = n + 1
        action = addrFallbackAnswered(fallback, answer.status, answer.body, keys, "AAECAwQFBgcICQoLDA0OE" + Chr(65 + n))
    end while
    return { action: action, asked: asked }
end function

sub test_addresses_fall_back_to_the_address_that_proves_it()
    keys = authTestProofKeys()
    saved = "http://192.168.1.20:7539"
    kept = ["http://10.0.0.5:7539", "http://192.168.1.30:7539", "http://100.101.102.103:7539", "https://nas.tail1234.ts.net"]
    tried = addrTestFallBack(saved, kept, keys)
    tkEqual(tried.action.kind, "move")
    tkEqual(tried.action.address, "https://nas.tail1234.ts.net")
    tkEqual(tried.action.meta.tokenEndpoint, "https://nas.tail1234.ts.net/api/oauth/token")
    ' The tailnet's addresses first: the home address didn't answer.
    tkEqual(tried.asked.Count(), 3)
    tkEqual(Left(tried.asked[0], 51), "http://100.101.102.103:7539/api/server?challenge=AA")
    tkEqual(Left(tried.asked[1], 49), "https://nas.tail1234.ts.net/api/server?challenge=")
    tkEqual(tried.asked[2], "https://nas.tail1234.ts.net/.well-known/oauth-authorization-server")
    ' The device that couldn't prove it got the challenge and the proof's id,
    ' nothing else; nothing after it.
    tkTrue(Instr(1, tried.asked[0], "&proof_id=17") > 0, tried.asked[0])
    tkEqual(Instr(1, tried.asked[0], "pley_"), 0, "no token in the address")
end sub

sub test_addresses_a_proof_passed_on_from_another_address_doesnt_count()
    keys = authTestProofKeys()
    tried = addrTestFallBack("https://nas.tail1234.ts.net", ["http://192.168.1.30:7539", "http://10.0.0.5:7539"], keys)
    tkEqual(tried.action.kind, "none")
    tkEqual(tried.asked.Count(), 2, "each address asked once, for the challenge only")
end sub

sub test_addresses_metadata_of_another_address_moves_nothing()
    keys = authTestProofKeys()
    fallback = addrFallback("http://192.168.1.20:7539", ["https://nas.tail1234.ts.net"], [])
    action = addrFallbackNext(fallback, "AAECAwQFBgcICQoLDA0ODw", keys.proofId)
    answer = addrTestNetwork(action.url, keys)
    action = addrFallbackAnswered(fallback, answer.status, answer.body, keys, "AAECAwQFBgcICQoLDA0OEA")
    tkEqual(action.kind, "metadata")
    action = addrFallbackAnswered(fallback, 200, authTestMetadata(), keys, "AAECAwQFBgcICQoLDA0OEQ")
    tkEqual(action.kind, "none", "its issuer is another address")
end sub

sub test_addresses_nothing_to_try()
    keys = authTestProofKeys()
    tkEqual(addrFallbackNext(addrFallback("http://192.168.1.20:7539", [], []), "AAECAwQFBgcICQoLDA0ODw", keys.proofId).kind, "none")
    tkEqual(addrFallbackNext(addrFallback("http://192.168.1.20:7539", ["http://192.168.1.20:7539"], []), "AAECAwQFBgcICQoLDA0ODw", keys.proofId).kind, "none")
end sub

sub test_addresses_the_sign_in_and_the_server_move_together()
    keys = authTestProofKeys()
    saved = "http://192.168.1.20:7539"
    tried = addrTestFallBack(saved, ["http://100.101.102.103:7539", "https://nas.tail1234.ts.net", "http://10.0.0.5:7539"], keys)
    tkEqual(tried.action.kind, "move")
    tokens = { issuer: saved, tokenEndpoint: saved + "/api/oauth/token", revocationEndpoint: saved + "/api/oauth/revoke", access: "pley_at_1", refresh: "pley_rt_1", expiresAt: 100, scope: "library play", proof: keys }
    moved = addrMovedTokens(tokens, tried.action.meta)
    tkEqual(moved.issuer, "https://nas.tail1234.ts.net")
    tkEqual(moved.tokenEndpoint, "https://nas.tail1234.ts.net/api/oauth/token")
    tkEqual(moved.revocationEndpoint, "https://nas.tail1234.ts.net/api/oauth/revoke")
    tkEqual(moved.access, "pley_at_1", "the same tokens")
    tkEqual(moved.refresh, "pley_rt_1")
    tkEqual(moved.proof, keys, "the same key")
    tkEqual(tokens.issuer, saved, "the tokens before stay as they were")
    section = tkRegistrySection()
    tokensSave(section, tokens)
    tokensSave(section, moved)
    tokensWipe(section, saved)
    tkInvalid(tokensLoad(section, saved))
    tkEqual(tokensLoad(section, "https://nas.tail1234.ts.net").refresh, "pley_rt_1")

    list = [{ url: saved, name: "Den", id: "abc", lastUsed: 100, addresses: ["http://100.101.102.103:7539", "https://nas.tail1234.ts.net", "http://10.0.0.5:7539"] }, { url: "https://nas.tail1234.ts.net", name: "Den again", id: "", lastUsed: 5, addresses: [] }, { url: "http://box:7539", name: "Box", id: "", lastUsed: 50, addresses: [] }]
    servers = addrMovedServers(list, saved, "https://nas.tail1234.ts.net")
    tkEqual(servers, [{ url: "https://nas.tail1234.ts.net", name: "Den", id: "abc", lastUsed: 100, addresses: [saved, "http://100.101.102.103:7539", "http://10.0.0.5:7539"] }, { url: "http://box:7539", name: "Box", id: "", lastUsed: 50, addresses: [] }])
    tkEqual(serversParse(serversSerialize(servers)), servers, "kept across starts")
end sub

sub test_addresses_kept_with_the_saved_server()
    list = [{ url: "http://192.168.1.20:7539", name: "Den", id: "", lastUsed: 100, addresses: [] }, { url: "http://box:7539", name: "Box", id: "", lastUsed: 50, addresses: ["http://10.0.0.9:7539"] }]
    kept = addrWithKept(list, "http://192.168.1.20:7539", ["https://nas.tail1234.ts.net"])
    tkEqual(kept[0].addresses, ["https://nas.tail1234.ts.net"])
    tkEqual(kept[1].addresses, ["http://10.0.0.9:7539"])
    tkEqual(list[0].addresses, [], "the list before stays as it was")
    ' Chosen again from the list, a server keeps them.
    again = serversWith(kept, { url: "http://192.168.1.20:7539", name: "Den", id: "", lastUsed: 200 })
    tkEqual(again[1].addresses, ["https://nas.tail1234.ts.net"])
end sub

sub test_addresses_what_the_roku_keeps_for_the_server_follows_it()
    old = "http://192.168.1.20:7539"
    address = "https://nas.tail1234.ts.net"
    tkEqual(addrMovedKey(old, old, address), address)
    tkEqual(addrMovedKey(old + "|3|12", old, address), address + "|3|12")
    tkEqual(addrMovedKey(old + "#pin", old, address), address + "#pin")
    tkEqual(addrMovedKey("theme " + old + " 3", old, address), "theme " + address + " 3")
    tkEqual(addrMovedKey("http://192.168.1.20:75390|3", old, address), "", "another port")
    tkEqual(addrMovedKey("server:" + old, old, address), "", "the tokens move on their own")
    tkEqual(addrMovedKey("date", old, address), "")

    section = tkRegistrySection()
    section.Write(old, "2")
    section.Write(old + "#ids", "1,2")
    section.Write("http://box:7539", "1")
    section.Write("theme", "midnight")
    addrMoveKeys(section, old, address)
    tkEqual(section.Read(address), "2")
    tkEqual(section.Read(address + "#ids"), "1,2")
    tkFalse(section.Exists(old))
    tkFalse(section.Exists(old + "#ids"))
    tkEqual(section.Read("http://box:7539"), "1")
    tkEqual(section.Read("theme"), "midnight")
    tkEqual(section.flushes, 1)

    playback = tkRegistrySection()
    aqRemember(playback, old, 8000, 1000)
    aqMoveServer(playback, old, address)
    tkEqual(aqRemembered(playback, address, 1000), 8000)
    tkEqual(aqRemembered(playback, old, 1000), 0)

    sync = tkRegistrySection()
    syncRemember(sync, syncKey(old, 12), 300)
    syncRemember(sync, syncKey("http://box:7539", 12), -200)
    syncMoveServer(sync, old, address)
    tkEqual(syncOffset(sync, syncKey(address, 12)), 300)
    tkEqual(syncOffset(sync, syncKey(old, 12)), 0)
    tkEqual(syncOffset(sync, syncKey("http://box:7539", 12)), -200)
end sub

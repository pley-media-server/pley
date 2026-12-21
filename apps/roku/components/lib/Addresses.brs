' The server's other addresses (docs/API.md, "The server's other
' addresses"): its address on the home network and on the owner's tailnet,
' which the server tells signed-in apps. The app keeps them with the saved
' server, and when the saved address doesn't answer it tries them in turn
' and moves to the first where the server proves it holds the sign-in's
' key. These are the decisions; the API task sends the requests.

' How long each address tried gets, in ms.
function addrTryMs() as integer
    return 3000
end function

' The addresses kept from answer (GET /api/server/addresses, parsed) for
' the server saved at saved: the http and https origins of the entries on
' the home network or the tailnet, in the server's order, without the saved
' address and without repeats. None for an answer that can't be read.
function addrKeep(saved as string, answer as dynamic) as object
    kept = []
    data = httpObject(answer)
    if data = invalid then return kept
    savedOrigin = urlOrigin(saved)
    if savedOrigin = invalid then savedOrigin = saved
    for each entry in httpArray(data.addresses)
        if kept.Count() >= serversAddressesMax() then exit for
        fields = httpObject(entry)
        if fields <> invalid
            network = httpString(fields.network)
            url = urlOrigin(httpString(fields.url))
            if (network = "local" or network = "tailscale") and url <> invalid and url <> savedOrigin and not addrHas(kept, url) then kept.Push(url)
        end if
    end for
    return kept
end function

function addrHas(list as object, url as string) as boolean
    for each other in list
        if other = url then return true
    end for
    return false
end function

' The order the kept addresses are tried in when failed doesn't answer:
' those on another network than failed's first, as kept has them. A home
' address that doesn't answer usually means the Roku is elsewhere, and a
' tailnet address that the way to the tailnet is down.
function addrTryOrder(failed as string, kept as object) as object
    failedOrigin = urlOrigin(failed)
    if failedOrigin = invalid then failedOrigin = failed
    onTailnet = urlOnTailnet(failed)
    first = []
    last = []
    for each url in kept
        if url <> failedOrigin
            if urlOnTailnet(url) = onTailnet
                last.Push(url)
            else
                first.Push(url)
            end if
        end if
    end for
    first.Append(last)
    return first
end function

' --- Falling back ---

' Whether a server may move to url: https anywhere, plain http only on the
' home network or the tailnet, as sign-in has it (urlUnencrypted). The
' addresses come from the server, and the sign-in's tokens would go there.
function addrMayMove(url as string) as boolean
    if urlOrigin(url) = invalid then return false
    return not urlUnencrypted(url)
end function

' The addresses of the servers this Roku keeps besides the one at current:
' the saved servers (serversParse) and the sign-ins kept in tokens (the
' registry section tokensKey names them in).
function addrElsewhere(current as string, servers as object, tokens as object) as object
    elsewhere = []
    for each server in servers
        if server.url <> current then elsewhere.Push(server.url)
    end for
    prefix = tokensKey("")
    for each key in tokens.GetKeyList()
        issuer = Mid(key, Len(prefix) + 1)
        if Left(key, Len(prefix)) = prefix and issuer <> current then elsewhere.Push(issuer)
    end for
    return elsewhere
end function

' Whether url is on the host of one of elsewhere's addresses.
function addrOnHostOf(url as string, elsewhere as object) as boolean
    parts = urlParse(url)
    if parts = invalid then return false
    for each other in elsewhere
        theirs = urlParse(other)
        if theirs <> invalid and theirs.host = parts.host then return true
    end for
    return false
end function

' A fall back from failed to the kept addresses: { order, index, url, action,
' challenge }. Nothing is sent to an address the server may not move to
' (addrMayMove), nor to the host of another server this Roku keeps
' (elsewhere, from addrElsewhere): the move would overwrite that server's
' sign-in and what the Roku keeps for it.
function addrFallback(failed as string, kept as object, elsewhere as object) as object
    order = []
    for each url in addrTryOrder(failed, kept)
        if addrMayMove(url) and not addrOnHostOf(url, elsewhere) then order.Push(url)
    end for
    return { order: order, index: -1, url: "", stage: "", challenge: "" }
end function

' The next address's request, which carries nothing but challenge and the
' sign-in's proof_id: { kind: "prove", address, url }; or { kind: "none" }
' once every address was tried.
function addrFallbackNext(fallback as object, challenge as string, proofId as string) as object
    fallback.index = fallback.index + 1
    if fallback.index >= fallback.order.Count()
        fallback.stage = ""
        return { kind: "none" }
    end if
    fallback.url = fallback.order[fallback.index]
    fallback.stage = "prove"
    fallback.challenge = challenge
    return { kind: "prove", address: fallback.url, url: fallback.url + urlWithQuery("/api/server", { challenge: challenge, proof_id: proofId }) }
end function

' What follows the answer (status, body) to the step under way, for the
' sign-in's keys (authParseProof): the address's metadata once it proved
' it holds them ({ kind: "metadata", address, url }); the move once its
' metadata is its own ({ kind: "move", address, meta }, meta as
' authParseMetadata gives it); else the next address (addrFallbackNext,
' with challenge, a new one).
function addrFallbackAnswered(fallback as object, status as integer, body as dynamic, keys as object, challenge as string) as object
    if fallback.stage = "prove"
        if authProofVerdict(status, body, keys, fallback.url, fallback.challenge) = "proved"
            fallback.stage = "metadata"
            return { kind: "metadata", address: fallback.url, url: fallback.url + "/.well-known/oauth-authorization-server" }
        end if
    else if fallback.stage = "metadata" and status = 200
        meta = authParseMetadata(body, fallback.url)
        if meta.ok
            fallback.stage = "moved"
            return { kind: "move", address: fallback.url, meta: meta }
        end if
    end if
    return addrFallbackNext(fallback, challenge, keys.proofId)
end function

' --- Moving ---

' The sign-in's tokens at the address they moved to: the same tokens, its
' issuer and endpoints (meta, from authParseMetadata) the address's own.
function addrMovedTokens(tokens as object, meta as object) as object
    moved = {}
    moved.Append(tokens)
    moved.issuer = meta.issuer
    moved.tokenEndpoint = meta.tokenEndpoint
    moved.revocationEndpoint = meta.revocationEndpoint
    return moved
end function

' The saved servers with the one at old moved to address, old first among
' its others. Another saved at address gives way to it.
function addrMovedServers(list as object, old as string, address as string) as object
    out = []
    for each server in list
        if server.url = old
            moved = {}
            moved.Append(server)
            moved.url = address
            others = [old]
            for each url in httpArray(server.addresses)
                if url <> address and url <> old and others.Count() < serversAddressesMax() then others.Push(url)
            end for
            moved.addresses = others
            out.Push(moved)
        else if server.url <> address
            out.Push(server)
        end if
    end for
    return out
end function

' The saved servers with kept as the other addresses of the one at url.
function addrWithKept(list as object, url as string, kept as object) as object
    out = []
    for each server in list
        if server.url = url
            entry = {}
            entry.Append(server)
            entry.addresses = kept
            out.Push(entry)
        else
            out.Push(server)
        end if
    end for
    return out
end function

' The registry sections whose keys name a server by its address, which
' follow it when it moves: "<address>", "<address>|<profile>…",
' "<address>#pin", "theme <address> <profile>". The tokens, the saved list,
' the playback ceilings (aqMoveServer) and the subtitle offsets
' (syncMoveServer) move on their own.
function addrServerSections() as object
    return ["dates", "household", "startAs", "appearance", "requests", "libraryViews", "liveViews", "searches"]
end function

' key with the server's address old in it written as address, or "" when
' key isn't the server's: old stands at the start or after a space, and
' ends the key or comes before "|", "#" or a space.
function addrMovedKey(key as string, old as string, address as string) as string
    at = Instr(1, key, old)
    while at > 0
        before = ""
        if at > 1 then before = Mid(key, at - 1, 1)
        after = Mid(key, at + Len(old), 1)
        if (before = "" or before = " ") and (after = "" or after = "|" or after = "#" or after = " ")
            return Left(key, at - 1) + address + Mid(key, at + Len(old))
        end if
        at = Instr(at + 1, key, old)
    end while
    return ""
end function

' Moves what section (a roRegistrySection, or a stand-in in tests) keeps
' for the server at old to address.
sub addrMoveKeys(section as object, old as string, address as string)
    changed = false
    for each key in section.GetKeyList()
        moved = addrMovedKey(key, old, address)
        if moved <> ""
            section.Write(moved, section.Read(key))
            section.Delete(key)
            changed = true
        end if
    end for
    if changed then section.Flush()
end sub

"""The server's other addresses (docs/API.md, "The server's other
addresses"): its address on the home network and those on the owner's
tailnet (Tailscale). The service keeps them with the sign-in, and moves
there when the saved address stops answering, once the server there proves
it is the one signed in to (auth.Tokens)."""

from __future__ import annotations

import ipaddress
import re
import urllib.parse

from .api import DEFAULT_PORT, is_private_address, normalize

# The most kept, in the server's order.
MOST = 16
NETWORKS = ("local", "tailscale")
TAILNET = (ipaddress.ip_network("100.64.0.0/10"), ipaddress.ip_network("fd7a:115c:a1e0::/48"))
TAILNET_NAME = ".ts.net"
NAME = re.compile(r"[a-z0-9_.-]+")


def _host(url):
    """`url`'s scheme, host (lower-case, an IPv6 address unbracketed) and
    port (None when it isn't written), for an absolute http or https
    address without user info; None for anything else."""
    if not isinstance(url, str):
        return None
    try:
        parts = urllib.parse.urlsplit(url)
        port = parts.port
    except ValueError:
        return None
    if parts.scheme not in ("http", "https") or "@" in parts.netloc or not parts.hostname:
        return None
    if port is not None and not 0 < port < 65536:
        return None
    host = parts.hostname.lower()
    if ":" in host:
        try:
            host = str(ipaddress.IPv6Address(host))
        except ValueError:
            return None
    elif not NAME.fullmatch(host):
        return None
    return parts.scheme, host, port


def origin(url) -> str | None:
    """`url` written as a server writes its issuer: lower-case scheme and
    host, the port only when it isn't the scheme's own, no path; None for
    anything but an absolute http or https address without user info."""
    found = _host(url)
    if found is None:
        return None
    scheme, host, port = found
    default = 443 if scheme == "https" else 80
    if ":" in host:
        host = "[" + host + "]"
    return "%s://%s%s" % (scheme, host, "" if port in (None, default) else ":%d" % port)


def on_tailnet(url) -> bool:
    """Whether `url` is on a tailnet: an address in Tailscale's ranges, or a
    name under ts.net (not ts.net itself)."""
    found = _host(url)
    if found is None:
        return False
    host = found[1]
    try:
        ip = ipaddress.ip_address(host)
    except ValueError:
        return host.endswith(TAILNET_NAME)
    return any(ip.version == net.version and ip in net for net in TAILNET)


def may_move(url) -> bool:
    """Whether a move may try `url`, checked before anything, the challenge
    included, is sent there: https anywhere, plain http only to an address
    on the home network (those api.check_unencrypted lets through) or on a
    tailnet. The addresses come from the server, and the move's tokens
    never go over plain http beyond them. The socket's own check still
    follows, but a name off the tailnet over plain http is refused before
    it is looked up: what it resolves to doesn't make it home."""
    found = _host(url)
    if found is None:
        return False
    if found[0] == "https":
        return True
    return is_private_address(found[1]) or on_tailnet(url)


def keep(saved: str, answer) -> list:
    """What to keep of GET /api/server/addresses' `answer` for the server
    saved at `saved`: the addresses on the home network or a tailnet, as
    origins, each once and without the saved one, at most MOST, in the
    server's order. Nothing from an answer that can't be read."""
    addresses = answer.get("addresses") if isinstance(answer, dict) else None
    if not isinstance(addresses, list):
        return []
    mine = origin(saved)
    kept = []
    for entry in addresses:
        if not isinstance(entry, dict) or entry.get("network") not in NETWORKS:
            continue
        url = origin(entry.get("url"))
        if url is None or url == mine or url in kept:
            continue
        kept.append(url)
        if len(kept) == MOST:
            break
    return kept


def try_order(failed: str, kept: list) -> list:
    """The kept addresses to try when `failed` stops answering: those on
    the other network first (a Kodi away from home, or off the tailnet),
    each kept in its order."""
    gone = origin(failed)
    rest = [address for address in kept if origin(address) != gone]
    tailnet = on_tailnet(failed)
    return [a for a in rest if on_tailnet(a) != tailnet] + [a for a in rest if on_tailnet(a) == tailnet]


def candidates(typed: str) -> list:
    """The addresses to try, in order, for an address typed in Choose a
    server: as normalize writes it, and a tailnet's name typed without a
    scheme or port at its https address first, which `tailscale serve`
    gives it. Nothing for what isn't an address."""
    try:
        address = normalize(typed)
    except ValueError:
        return []
    text = typed.strip()
    host = urllib.parse.urlsplit(address).hostname or ""
    bare = "://" not in text and urllib.parse.urlsplit("http://" + text).port is None
    if bare and host.endswith(TAILNET_NAME) and address == "http://%s:%d" % (host, DEFAULT_PORT):
        return ["https://" + host, address]
    return [address]

# Watch Pley away from home

Pley has no relay service and never opens a port on your router. Devices away
from home reach your server through a VPN, a reverse proxy or a tunnel, which you
set up yourself. If someone else runs the server, see
[Join someone's server](../join-a-server.md).

## Choose a way in

| Way | Good for | What it takes |
|---|---|---|
| [Tailscale or another VPN](#tailscale-or-another-vpn) | You and your household, on phones and computers | The VPN's app on every device |
| [Reverse proxy](#reverse-proxy) | Friends, and TVs away from home | A domain name, and an open port on your router |
| [Cloudflare Tunnel](#cloudflare-tunnel) | Networks where you can't open a port | A domain on Cloudflare, whose terms restrict video |

A VPN is the least work and keeps Pley off the internet.

> [!WARNING]
> Don't forward port 7539 on your router. Pley has no encryption of its own, so
> passwords would cross the internet readable, and Pley's apps refuse to sign in
> over such a connection.

## Tailscale or another VPN

1. Install the VPN on the computer that runs Pley, and on each phone or computer
   you watch on. For Tailscale, sign in to the same account everywhere.
2. Let devices on the VPN reach Pley:
   - **Windows**: run Pley's Setup again. On the **Network** page, choose **Every
     network, those that come later too**. On the **Windows Firewall** page, choose
     **Any address, through a VPN such as Tailscale too**.
   - **Docker**: nothing, if you published the port as `7539:7539`.
   - **Others**: in Pley, open **Settings → Network** and set **Listen on** to
     **Every network**.

   ![Listen on in Pley's network settings, with Every network chosen](../../images/guide/listen-on.webp)

3. If the computer has a firewall, let in TCP port 7539, as in
   [Linux](../install/linux.md#firewall) or
   [Synology](../install/synology.md#firewall).
4. Find the server's address on the VPN. For Tailscale, run `tailscale ip -4` on
   the server. The address starts with `100.`.
5. On your phone, turn the VPN on. In the Pley app, type that address, such as
   `100.64.0.10`. In a browser, open `http://100.64.0.10:7539`.

Apps don't find a server by themselves across a VPN. With Tailscale, you can also
type the server's full name, which ends in `.ts.net`.

The connection is `http://`, and the VPN encrypts it. Pley's apps accept that for
Tailscale's addresses and for private ones, such as `192.168.1.10`.

A TV that can't run the VPN's app needs one of the other two ways.

## Reverse proxy

A reverse proxy is a program that answers on the internet with HTTPS and passes
each request on to Pley.

1. Finish Pley's setup and follow
   [Before you open Pley to the internet](security.md#before-you-open-pley-to-the-internet).
2. Point a name you own, such as `media.example.com`, at your home's public
   address. If that address changes, use your router's dynamic DNS.
3. On your router, forward TCP port 443 to the computer that runs the proxy. Most
   proxies also need port 80 to get a certificate.
4. Set up the proxy. [Reverse proxies and HTTPS](reverse-proxy.md) has the
   settings for Caddy, nginx, Nginx Proxy Manager and Traefik.
5. Turn Wi-Fi off on your phone and open `https://media.example.com`. In Pley's
   apps, type the same address.

Some internet providers share one public address between many customers (CGNAT).
If the internet address your router shows is between `100.64.0.0` and
`100.127.255.255`, or isn't the one that websites see, no port can be opened. Use a
VPN or a tunnel.

## Cloudflare Tunnel

A small program on your server connects out to Cloudflare, which answers at your
address with HTTPS. Your router stays closed. A tunnel has two limits:

- Cloudflare's
  [terms](https://www.cloudflare.com/service-specific-terms-application-services/)
  for customers below Enterprise ask you to use its paid services for video, and
  let it restrict those who don't.
- Cloudflare ends a request that gets no answer for about two minutes, so
  [casting](../watch/casting-and-remote.md) can fail when a video is slow to
  start.

The steps are in the **Cloudflare Tunnel** tab of
[Set up your proxy](reverse-proxy.md#set-up-your-proxy).

## Quality away from home

Your home's upload speed limits what others can watch. On **Automatic**, Pley
lowers the quality to fit the connection, so the server has to convert video.
[Hardware transcoding](transcoding.md) lets it do that for several people at once.

Each person can [choose a quality](../watch/playback.md#choose-the-quality).
Administrators can't set a limit on quality or bandwidth away from home.

## If it doesn't work

| What you see | What to do |
|---|---|
| The app says the connection isn't encrypted | You typed an `http://` address that is on the internet. Use the `https://` one, or the VPN's |
| The app says the server calls itself something else | The proxy changes the address. See [its fixes](reverse-proxy.md#if-it-doesnt-work) |
| Nothing answers over the VPN | Check steps 2 and 3 [above](#tailscale-or-another-vpn), and that the VPN is on at both ends |
| It works at home but not on mobile data | Check that the name points at your public address and that port 443 is forwarded to the proxy |
| It works on mobile data but not at home | Your router can't reach its own public address. At home, use your server's own address, such as `http://192.168.1.10:7539` |

For anything else, see
[Connecting and signing in](../troubleshooting/connection.md).

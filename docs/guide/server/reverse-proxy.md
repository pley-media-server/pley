# Reverse proxies and HTTPS

Give Pley an address such as `https://media.example.com`. Pley serves plain HTTP
on port 7539, and a reverse proxy in front of it adds the encryption. A VPN takes
less work: see [Watch away from home](remote-access.md) to choose.

## Before you start

- Pley needs a name of its own, such as `media.example.com`. It doesn't work in a
  folder of another site, as in `example.com/pley`.
- That name must point at your home's public address, and your router must forward
  ports 443 and 80 to the proxy. A tunnel needs neither.
- A proxy on a rented server must reach Pley over a VPN. Pley trusts a proxy only on
  the same computer or a private network, and apps can't sign in through any other.
- Don't put another sign-in page in front of Pley, such as a password in the proxy.
  Pley's apps can't get past it.

## Set up your proxy

In these examples, `media.example.com` is your name and `127.0.0.1:7539` is Pley on
the same computer as the proxy. If Pley is on another computer, or the proxy runs in
a container, use the address of Pley's computer, such as `192.168.1.10:7539`.

<!-- tabs -->

#### Caddy

Caddy gets the certificate by itself.

```caddyfile title="Caddyfile"
media.example.com {
	reverse_proxy 127.0.0.1:7539
}
```

Run `sudo systemctl reload caddy`, or restart Caddy's container.

#### nginx

Get a certificate first, for example with
`sudo certbot certonly --nginx -d media.example.com`. Then add:

```nginx title="/etc/nginx/conf.d/pley.conf"
map $http_upgrade $connection_upgrade {
    default upgrade;
    ''      close;
}

# Refuses names that aren't yours. Remove this block if nginx already has a
# default server for port 443.
server {
    listen 443 ssl default_server;
    ssl_reject_handshake on;
}

server {
    listen 443 ssl;
    http2 on;
    server_name media.example.com;

    ssl_certificate     /etc/letsencrypt/live/media.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/media.example.com/privkey.pem;

    client_max_body_size 25m;

    location / {
        proxy_pass http://127.0.0.1:7539;
        proxy_http_version 1.1;
        proxy_set_header Host $http_host;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
        proxy_buffering off;
        proxy_read_timeout 240s;
    }
}
```

Before nginx 1.25.1, remove `http2 on;` and write `listen 443 ssl http2;`. If another
file already has the `map` block, remove it here.

Check the file and load it with `sudo nginx -t && sudo systemctl reload nginx`.

#### Nginx Proxy Manager

1. Open **Hosts → Proxy Hosts** and click **Add Proxy Host**.
2. Fill in the details:

   | Field | Value |
   |---|---|
   | **Domain Names** | `media.example.com` |
   | **Scheme** | `http` |
   | **Forward Hostname / IP** | `192.168.1.10`, the address of the computer Pley runs on. Not `127.0.0.1`, which is the proxy's own container |
   | **Forward Port** | `7539` |
   | **Websockets Support** | On |
   | **Cache Assets** | Off |

3. For the SSL certificate, choose **Request a new Certificate**, and turn on
   **Force SSL** and **HTTP/2 Support**.
4. In the advanced settings, paste this in **Custom Nginx Configuration**:

   ```nginx
   proxy_buffering off;
   proxy_read_timeout 240s;
   ```

5. Save.

Before version 2.17, an address with a port needs
[one more step](#when-your-address-has-a-port).

#### Traefik

This is Pley's whole Compose file for a Traefik that reads Docker labels:

```yaml title="compose.yaml"
services:
  pley:
    image: ghcr.io/pley-media-server/pley:latest
    container_name: pley
    restart: unless-stopped
    stop_grace_period: 30s
    shm_size: 2gb
    environment:
      PUID: 1000
      PGID: 1000
    volumes:
      - /srv/pley:/config
      - /srv/media:/media:ro
    networks:
      - proxy
    labels:
      traefik.enable: "true"
      traefik.http.routers.pley.rule: Host(`media.example.com`)
      traefik.http.routers.pley.entrypoints: websecure
      traefik.http.routers.pley.tls.certresolver: letsencrypt
      traefik.http.services.pley.loadbalancer.server.port: "7539"

networks:
  proxy:
    external: true
```

Replace `proxy` with the network your Traefik is on, and `websecure` and
`letsencrypt` with the names of its HTTPS entry point and certificate resolver. This
file publishes no port, so only Traefik reaches Pley: see
[what that changes](#close-pleys-own-port).

#### Cloudflare Tunnel

Your domain must already be on Cloudflare, whose terms
[restrict video](remote-access.md#cloudflare-tunnel).

1. In Cloudflare's dashboard, open **Networking → Tunnels** and click **Create a
   tunnel**. Give it a name and click **Create Tunnel**.
2. Choose your system and run the command it shows on the computer that runs Pley.
   This installs `cloudflared`, which connects to Cloudflare. Click **Continue**.
3. Open the tunnel's **Routes** tab and choose **Add route → Published
   application**.
4. Enter the subdomain `media` and your domain. As **Service URL**, enter
   `http://localhost:7539`.
5. Click **Add route**.

<!-- /tabs -->

On a Synology NAS, use DSM's own proxy, in **Control Panel → Login Portal →
Advanced → Reverse Proxy**. Make a rule from HTTPS, `media.example.com` and port 443
to HTTP, `localhost` and port 7539. On the rule's **Custom Header** tab, choose
**Create → WebSocket**. In its advanced settings, raise the read timeout to 240
seconds.

## Check that it works

1. On your phone, turn Wi-Fi off and open `https://media.example.com`.
2. In a Pley app, type the same address and sign in.
3. [Invite your friends](people.md#invite-a-friend) while you're at this address, so
   that their links work outside your home.

## What Pley needs from a proxy

For a proxy that isn't listed above:

| What it must do | Why |
|---|---|
| Pass `Host` on as it came, with the port | Apps sign in only if Pley knows the address you typed |
| Set `X-Forwarded-Proto` to `https` | For the same reason |
| Add the visitor to `X-Forwarded-For` | Otherwise all visitors count as one for sign-in limits |
| Send answers on at once, without buffering | Video and live updates are streams |
| Wait 4 minutes for an answer | Starting a cast can take 3 |
| Accept uploads of 25 MB | Posters |
| Pass WebSockets on | Jellyfin apps and Plex tools use them |
| Keep the capitals in header names | Some older Samsung TVs need them. HAProxy and Envoy change them unless told otherwise |

## When your address has a port

With an address such as `https://media.example.com:9999`, some proxies pass the
name on without `:9999`. Pley works in the browser, but apps refuse to sign in.
Nginx Proxy Manager before version 2.17 does this, and nginx with `$host` in place of
`$http_host`.

1. Open Pley in a browser at the address with its port, and sign in as an
   administrator.
2. Go to **Settings → Network → Reached through a reverse proxy**.
3. Choose **Add https://media.example.com:9999**. If the button isn't there, type
   the address and choose **Add**. It applies at once.

   ![Reached through a reverse proxy in Pley's network settings, warning that apps can't sign in at this address, with a button that adds it](../../images/guide/proxy-warning.webp)

## Close Pley's own port

This is optional. With Pley's port closed, the proxy is the only way in. Apps at
home then don't find Pley by themselves, and Pley can't
[cast](../watch/casting-and-remote.md) to Google Cast and AirPlay devices.

If the proxy runs on the same computer, outside Docker:

- With Pley in Docker, publish the port as `"127.0.0.1:7539:7539"`.
- Otherwise, set **Settings → Network → Listen on** to **Only this computer**.

### Pley and the proxy in Docker

Put Pley on the proxy's network instead of publishing its port:

1. Find the network with `docker network ls`. Compose names it after the proxy's
   folder, such as `npm_default`.
2. In Pley's `compose.yaml`, replace `ports:` and the line below it with:

   ```yaml
       networks:
         - proxy
   ```

3. At the end of the file, add this with your network's name:

   ```yaml
   networks:
     proxy:
       name: npm_default
       external: true
   ```

4. Run `docker compose up -d`, and have the proxy forward to `http://pley:7539`.

## If it doesn't work

| What you see | What to do |
|---|---|
| The app says the server calls itself an address without the port | Follow [When your address has a port](#when-your-address-has-a-port) |
| The app says the server calls itself `http://…` | The proxy doesn't set `X-Forwarded-Proto` to `https` |
| The app says the server calls itself `127.0.0.1` or `pley` | The proxy doesn't pass `Host` on |
| 502 Bad Gateway | The proxy can't reach Pley. Check the address and port it forwards to |
| 504, or a cast that fails to start | Raise the proxy's read timeout to 240 seconds |

If the address doesn't open at all, start with
[Watch away from home](remote-access.md#if-it-doesnt-work).

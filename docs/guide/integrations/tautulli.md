# Use Tautulli with Pley

Tautulli can show what plays on Pley and keep statistics of it. Its setup asks
for a plex.tv account, which Pley doesn't have, so you connect the two by
editing Tautulli's `config.ini`. Only administrators can make the token it
needs.

## What works

- What plays right now
- History, from the day you connect it
- Statistics and graphs
- Libraries and recently added titles

**What doesn't:**

- Telling people apart: every play is listed under the user **Local**
- Stopping a stream
- Live TV
- Links to titles, in newsletters too: they lead to Plex's web app

To see who watches what, or to stop a stream, use Pley's own
[dashboard](../server/monitoring.md).

## Make a token and find the server's id

1. In Pley, [make a token](../integrations.md#make-a-token) with **See
   everyone's activity**. Under **Only from**, tick **This computer and home
   network**.
2. Open `http://192.168.1.10:7539/identity` in a browser, with your own server's
   address. Copy the value of `machineIdentifier`, without the quotes.

> [!WARNING]
> Don't leave **Only from** empty. Tautulli sends its token to plex.tv each time
> it starts, and with **Only from** set, nobody outside your network can use it.

## Edit config.ini

1. Start Tautulli once. It creates `config.ini` in its data folder, the one
   mounted at `/config` in Docker.
2. In the same folder, open `logs/tautulli.log` and find **Setup wizard login**.
   Note the user name and password on the next line.
3. Stop Tautulli, so that it doesn't overwrite your changes.
4. In `config.ini`, change the values below. The lines are already there, among
   many others.

<!-- tabs -->

#### On your network

```ini title="config.ini"
[General]
first_run_complete = 1

[PMS]
pms_ip = 192.168.1.10
pms_port = 7539
pms_identifier = YOUR_MACHINE_IDENTIFIER
pms_token = YOUR_TOKEN
```

#### Through HTTPS

```ini title="config.ini"
[General]
first_run_complete = 1

[PMS]
pms_ip = media.example.com
pms_port = 443
pms_ssl = 1
pms_url_manual = 1
pms_identifier = YOUR_MACHINE_IDENTIFIER
pms_token = YOUR_TOKEN
```

<!-- /tabs -->

## Start Tautulli

1. Start Tautulli, open it on port 8181 and sign in with the login from its log.
2. Change the password in Tautulli's settings, under **Web Interface**.
3. Play something in Pley. It appears on Tautulli's home page.

## If it doesn't work

- **"Your Plex.tv token is no longer valid."** This is expected: plex.tv doesn't
  know Pley's token. The bar stays at the top of each page and changes nothing.
  Don't fetch a new token: it would replace Pley's with one from plex.tv.
- **The setup wizard comes back.** `first_run_complete` isn't 1. Check that
  Tautulli was stopped when you edited the file, and that no section is in it
  twice.
- **Tautulli can't connect.** Check `pms_ip` and `pms_port`. In a Docker
  container, `127.0.0.1` is the container itself: use the server's address. If
  those are right, the token's **Only from** may leave Tautulli's address out.
- **Only your own plays show up.** The token lacks **See everyone's activity**.

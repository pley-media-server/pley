# Quick start: install Pley and play your first movie

Install Pley on a computer that stays on, such as a home server or a NAS, make
your account, add a folder of movies and watch one. If someone invited you to
their server, see [Join someone's server](join-a-server.md) instead.

## 1. Install Pley

Choose the system Pley will run on. The files to download are at
[pley.media/download](https://pley.media/download), and
[Requirements](requirements.md) lists what each system needs. Pley is free and
open source, under the [GNU AGPL](../../LICENSE).

<!-- tabs -->

#### Docker

For a Linux computer or NAS that has Docker with its Compose plugin.

1. Make a folder for Pley and save this file in it:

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
       ports:
         - "7539:7539"
       volumes:
         - /srv/pley:/config
         - /srv/media:/media:ro
   ```

2. Replace `/srv/media` with the folder that holds your media, and the numbers
   in `PUID` and `PGID` with those that the command `id` shows for your user and
   group. Pley keeps its own data in `/srv/pley`.
3. In that folder, start Pley and open its log:

   ```sh
   docker compose up -d
   docker compose logs -f pley
   ```

4. Copy the setup link from the log, then press <kbd>Ctrl</kbd>+<kbd>C</kbd>.

More: [Install Pley with Docker](install/docker.md).

#### Unraid

1. Open the **Apps** tab, search for Pley and install it.
2. Set **Media** to the share that holds your media and click **Apply**.
3. On the **Docker** tab, click Pley's icon and choose **Logs**. Note the setup
   code after `setup?code=`, such as `ABCD-EFGH`.
4. Click the icon again and choose **WebUI**.

More: [Install Pley on Unraid](install/unraid.md).

#### Synology

For a NAS with an Intel or AMD processor. On an ARM model, use
[Container Manager](install/synology.md#install).

1. In Package Center, open **Settings → Package Sources → Add**. Type the name
   `SynoCommunity` and the location `https://packages.synocommunity.com`.
2. Under **Community**, install **FFmpeg 8**, and on a NAS with Intel graphics
   **SynoCli Video Drivers** too. Accept DSM's warning about packages that aren't
   from Synology.
3. Download Pley's `.spk` file, choose **Manual Install** and pick it. Package
   Center then shows the setup link.
4. In **Control Panel → Shared Folder**, edit the folder that holds your media.
   Under **Permissions**, choose **System internal user** and give `pley`
   **Read only**.

More: [Install Pley on Synology](install/synology.md).

#### Windows

If your media is on a NAS or in your user folder, such as **Videos**, follow
[Install Pley on Windows](install/windows.md) instead of these steps.

1. Download the installer and open it. If Windows warns that it isn't signed,
   choose **More info → Run anyway**.
2. On the **Network** page, choose **Every network, those that come later too**.
   Otherwise phones and TVs can't reach Pley. Keep what Setup suggests on the
   other pages.
3. On the last page, keep **Open Pley in the browser** ticked and finish.

#### macOS

For a Mac with Apple silicon. On an Intel Mac, use [Docker](install/docker.md).

1. Download the `.dmg` file, open it and drag PleyServer to Applications.
2. Open PleyServer. macOS refuses the first time: click **Done**, then **Open
   Anyway** in **System Settings → Privacy & Security**.
3. If macOS asks, let PleyServer find devices on your local network. Your browser
   opens the setup page.
4. In the menu bar, click Pley's icon and turn on **Start Pley at Login**.

More: [Install Pley on a Mac](install/macos.md).

#### Linux

1. Install FFmpeg 7.1 or newer. Debian 12 and Ubuntu 24.04 have an older one:
   there, follow [Install Pley on Linux](install/linux.md) instead of these
   steps.
2. Download the `linux-x86_64` or `linux-arm64` archive and extract it.
3. In the extracted folder, install Pley as a service:

   ```sh
   sudo useradd --system --user-group --home-dir /var/lib/pley --shell /usr/sbin/nologin pley
   sudo install -m755 pley pley-transcoder /usr/local/bin/
   sudo cp pley.service /etc/systemd/system/
   sudo systemctl enable --now pley
   sudo journalctl -fu pley
   ```

4. Copy the setup link from the log, then press <kbd>Ctrl</kbd>+<kbd>C</kbd>.
5. Give the user `pley`
   [read access to your media](install/linux.md#let-pley-read-your-media).

More: [Install Pley on Linux](install/linux.md).

<!-- /tabs -->

## 2. Create your account

1. On Windows, macOS and Unraid, the setup page is already open in your browser.
   Elsewhere, open the setup link, such as
   `http://localhost:7539/setup?code=ABCD-EFGH`. From another computer, put
   [the server's address](#find-the-servers-address) in place of `localhost`.
2. Choose a username and a password of at least 8 characters. The link fills in
   **Setup code**. On Unraid, type the code you noted.
3. Choose **Create account**. This account is the server's administrator.
4. On **Your server**, check the name, the languages and the country. You can
   change them later in **Settings**.
5. Beside **Movie details**, choose **Add a key** and paste a key from TMDB, the
   site that movie posters and summaries come from.
   [Getting a key](libraries/metadata.md#add-a-tmdb-api-key) is free.

   ![Pley's setup page Your server, with a name, the languages, the country and a field for a TMDB key](../images/guide/setup-server.webp)

6. Choose **Continue**.

If you restart Pley before your account exists, it makes a new setup code.

Without a TMDB key, movies have no posters or summaries unless your folders hold
them. TV shows, music and audiobooks need no key. You can add one later in
**Settings → Metadata → TMDB API key**, and Pley then fetches what is missing.

## 3. Add a library

A library is one kind of media and the folders that hold it.

1. On **How would you like to start?**, choose **Start fresh**. If you come from
   Plex, choose **Bring over my Plex server** and follow
   [Moving from Plex](moving-from-plex.md) instead.
2. On **Your libraries**, type the folder of your movies or find it with
   **Browse…**. In Docker and on Unraid, it's under `/media`, such as
   `/media/movies`. On Synology, it's under `/volume1`, such as
   `/volume1/video/movies`.
3. Do the same for TV shows, music and audiobooks, and leave empty what you don't
   have.

   ![Pley's setup page Your libraries, with the folders of movies and TV shows filled in](../images/guide/setup-libraries.webp)

4. Choose **Start watching**.

Titles appear on Home while the scan runs, and you can play them right away.
Later, Pley picks up new files by itself. It never moves, renames or deletes your
media.

Pley reads titles from the names of files and folders:

```text
movies/Orbit (2025)/Orbit (2025).mkv
tv/Paper Lanterns (2022)/Season 01/Paper Lanterns - S01E01.mkv
```

See [Naming movies and shows](libraries/naming.md) for the rest. If a library
stays empty, Pley probably can't read its folder: see
[Missing or wrong titles](troubleshooting/library.md#the-library-is-empty).

More: [Add and scan libraries](libraries.md).

## 4. Watch

In the browser, open a title and choose **Play**. Any phone or computer at home
can do the same at the server's address, such as `http://192.168.1.10:7539`.

### Find the server's address

On the server's computer, run `ipconfig` on Windows or `hostname -I` on Linux, or
look in **System Settings → Network** on a Mac. For Unraid or Synology, it's the
address you open the NAS's own page at.

### Watch on your TV

1. Find your TV or streaming stick in [Compare the apps](apps.md) and install
   Pley on it.
2. Open Pley and pick your server. If it isn't listed, choose **Enter an
   address**, type the address, such as `192.168.1.10`, and choose **Connect**.
3. Scan the QR code on the TV with your phone, or open
   `http://192.168.1.10:7539/link` in a browser. Sign in if you're asked to.
4. Check the code, or type the one on the TV. Choose **Continue**, then
   **Allow**. The TV opens on Home.

If the TV can't reach the server, see
[Connecting and signing in](troubleshooting/connection.md).

## Next

- [People and profiles](server/people.md), for your home and your friends
- [Watch away from home](server/remote-access.md)
- [Hardware transcoding](server/transcoding.md), to convert video on a graphics
  card

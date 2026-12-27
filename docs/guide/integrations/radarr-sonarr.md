# Connect Radarr and Sonarr to Pley

Radarr and Sonarr can tell Pley to scan a movie or show as soon as they import
it, and Pley can send them the requests you approve. An administrator sets up
each of the two separately.

## What works

| Works | Doesn't |
|---|---|
| A scan after an import, rename or delete, from any number of them, with their **Emby / Jellyfin** connection | Their **Plex Media Server** connection, which signs in at plex.tv |
| Sending approved requests to one Radarr and one Sonarr (version 3 or newer) | Sending requests to a second one, such as a Radarr for 4K |
| A quality profile and root folder for what Pley sends | Tags on what Pley sends |

## Scan when a file is imported

Pley watches its folders, so new files usually show up without this. Connect
Radarr and Sonarr if your media is on a network drive, where new files can wait
for the next periodic scan.

1. In Pley, [make a token](../integrations.md#make-a-token) with **Manage
   libraries**.
2. In Radarr or Sonarr, open **Settings → Connect**, click the plus sign and
   choose **Emby / Jellyfin**.
3. Leave the triggers for import, upgrade, rename and delete on.
4. Fill in the fields:

   | Field | Value |
   |---|---|
   | **Host** | Pley's address without `http://`, such as `192.168.1.10` |
   | **Port** | `7539`, in place of the 8096 they suggest |
   | **Use SSL** | Off. On, with port 443, for an `https://` address |
   | **API Key** | The token |
   | **Send Notifications** | Off |
   | **Update Library** | On |

5. Click **Test**, then **Save**.

Do the same in the other tool. HolyArrs connects the same way, as a Jellyfin
server.

### When the folders have different paths

Radarr, Sonarr and Pley often see one folder under different paths, mostly in
Docker. Pley then can't place the path it's sent, and scans every library
instead. That finds the file too, but takes longer.

To have only the right folder scanned, fill in two more fields of the connection.
If you don't see them, click **Show Advanced** at the top of the **Connect** page
first.

| Field | Value | Example |
|---|---|---|
| **Map Paths From** | The folder as Radarr or Sonarr sees it | `/data` |
| **Map Paths To** | The same folder as Pley sees it | `/media` |

With this example, Radarr's `/data/movies/Orbit (2025)` is scanned as
`/media/movies/Orbit (2025)`.

## Send approved requests

[Turn on requests](../watch/requests.md#turn-on-requests) first.

1. In Pley, open **Settings → Requests**. Under **Radarr**, type its **Address**,
   such as `http://192.168.1.10:7878`, and its **API key**, which Radarr shows in
   **Settings → General** under **Security**.
2. Choose **Connect**. Radarr's version appears when it answers.
3. Choose a **Quality profile** and a **Root folder**. The folder must belong to
   one of Pley's libraries, or Pley won't see the movie when it arrives.

   ![Pley's request settings connected to Radarr, with a quality profile and a root folder chosen](../../images/guide/radarr.webp)

4. Do the same under **Sonarr**, usually on port 8989.
5. Choose **Save**.

The other choices have defaults. [Every setting](../reference/settings.md#requests)
lists them, with those for anime.

If you connect only one of them, approved requests for the other kind wait until
someone adds the title by hand. For who may ask, limits and approving, see
[Requests](../watch/requests.md).

## Subtitles from Bazarr

Bazarr needs no connection. Pley picks up the subtitles it saves beside a video
at the next scan, and reads their language from the file's name: see
[Naming movies and shows](../libraries/naming.md#subtitles).

## If it doesn't work

- **Test passes, but nothing is scanned.** The test accepts any token. Check
  that the token has **Manage libraries** and that **Update Library** is on.
- **"API Key is invalid".** The token was revoked or ended, or the tool runs at an
  address that the token's **Only from** leaves out.
- **Pley says Radarr or Sonarr couldn't be reached.** If Pley runs in Docker,
  `localhost` is Pley's own container: type the computer's address.
- **Pley says it answered with a redirect.** Add the tool's URL base to the
  address, as in `http://192.168.1.10:7878/radarr`.
- **Approving fails.** Choose a **Quality profile** and a **Root folder**, for
  Radarr and for Sonarr. If the message says that TMDB knows no TheTVDB id for
  the show, add it to Sonarr by hand.

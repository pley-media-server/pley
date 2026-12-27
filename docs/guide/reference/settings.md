# Every setting in Pley

What each setting does and its default. The tables follow the sidebar of
**Settings**, page by page. Only administrators see it, in the web and desktop apps.
On phones and tablets, the Android app has the Dashboard, Libraries, Users and
Invitations.

What each person chooses for themselves, such as their theme, language and
subtitles, is in [Your account](../watch/your-account.md).

On pages with a **Save** button, a change waits until you save it, and **Reset**
puts the saved values back. Saved changes apply without a restart, except the
**Transcode folder**. The **Test** buttons try what you typed before you save it.

## Dashboard

What the server is doing. This page has actions instead of settings.

| Section | What it shows and does |
|---|---|
| **Now playing** | Who plays what, and how. **Stop** ends a play, with a **Message** of up to 200 characters if you want one |
| **Resources** | Processor, memory, network and clients over the last five minutes |
| **Recently played** | What people finished |
| **Transcoder** | Its state, the encoder it uses and its running jobs |
| **Library scans**, **Finding intros and credits**, **Making seek previews** | Work under way, and what it waits for |
| **System** | Version, platform, uptime, data folder and counts |
| **Storage** | Space Pley's own files take. **Clean up** removes unused ones, **Back up now** copies the database |

See [Dashboard and logs](../server/monitoring.md) and
[Back up and restore Pley](../server/backups.md).

## Libraries

**Add library** opens this form. **Edit**, in a library's **More actions** menu,
opens it again.

| Setting | What it does | Default |
|---|---|---|
| **Type** | Movies, TV Shows, Music or Audiobooks. It can't be changed later | Movies |
| **Name** | What everyone sees | The type's name |
| **Folders** | The folders with the files. **Browse…**, or type a path | None |
| **Make collections from TMDB** | Movies only: groups movies into collections. Turning it off removes the ones it made. Needs a TMDB key | On |

These are on the page itself:

| Control | What it does |
|---|---|
| **Scan all**, **Scan** | Looks for new, changed and deleted files |
| **More actions → Force full rescan** | Reads every file again |
| **More actions → Cover…** | The library's picture, for apps that show one. Pley draws it unless you upload yours (up to 25 MB) |
| **More actions → Delete** | Removes the library and its watch history. The files stay |
| Drag, or **Move up** and **Move down** | The order everyone sees, unless they sort their own |
| **Import from Plex** | Brings in libraries, people and what they watched |

See [Add and scan libraries](../libraries.md) and
[Moving from Plex](../moving-from-plex.md).

## Live TV

Live TV has five tabs. **Groups** and **Channels** fill once a source has been read. See
[Set up Live TV](../live-tv.md) and [Record programs](../live-tv/recordings.md).

**Home users** are the people with **Member of this home** on, under
[Users](#users).

### Sources

**Add source** opens this form.

| Setting | What it does | Default |
|---|---|---|
| **Kind of source** | M3U playlist, Xtream Codes or HDHomeRun | M3U playlist |
| **Name** | What lists call it | The provider's address |
| **Playlist address** | M3U: the playlist's `http://` or `https://` address | None |
| **Server**, **User name**, **Password** | Xtream Codes: the account | None |
| **Address** | HDHomeRun: its name or IP address | None |
| **Guide (XMLTV)** | The address of a program guide, or the path of a guide on the server | The one the playlist or provider names. For an HDHomeRun, SiliconDust's |
| **Connections** | How many channels the provider lets the account play at once, up to 100. 0 is no limit. An HDHomeRun uses its number of tuners | 1. **Test** fills in what an Xtream Codes account has |
| **Sort groups A to Z** | Replaces the provider's order | Off |
| **When it's full, play its channels on another source** | Uses a source that has this on too and the same guide channel | Off |
| **Advanced → User agent** | The app name sent to the provider | Pley's own |

Each source in the list has a switch that turns it off without losing its
channels, and **Read again now**.

### Groups

| Control | What it does | Default |
|---|---|---|
| Switch beside a group | Shows or hides the group for everyone | Shown |
| **Show all**, **Hide all** | The same for a whole region | |

### Channels

| Control | What it does | Default |
|---|---|---|
| **Hide**, **Show** | Hides or shows the channels you chose, for everyone | Shown |
| **Name** | A name of your own | The source's |
| **Number** | The number people type to reach the channel | The source's |
| **Guide channel** | An id in the source's guide, or another guide's address with `#id` at the end | The one that matches |

### Options

| Setting | What it does | Default |
|---|---|---|
| **Open to** | Everyone, Home users or Administrators only | Everyone |
| **Profiles with an age limit** | Lets them watch Live TV. Channels have no ratings, so an age limit can't filter them | Off |
| **People** | One person at a time: as **Open to** says, always or never | As **Open to** says |
| **Deinterlace** | Makes 1080i and 576i channels smooth. This converts them | On |
| **Transcoded channels** | The most lines a converted channel has: 1080p, 720p or 480p | As the channel sends it |
| **Read again every** | How often channels and guides are read: 3 hours to a week | Every day |
| **Leave out channels that don't play** | Hides channels the provider sends nothing for, and divider rows | On |
| **Guide kept ahead** | 1 to 14 days of programs | 7 days |

### Recording

Recording is in beta.

| Setting | What it does | Default |
|---|---|---|
| **Record Live TV** | Turns recording on | Off |
| **Who may record** | Administrators only, Home users or Everyone who watches | Administrators only |
| **Who sees recordings** | Only who asked for them, Home users or Everyone who watches Live TV | Home users |
| **Extra time → Start early** | Recorded before each program, up to 60 minutes | 1 minute |
| **Extra time → End late** | Recorded after each program, up to 60 minutes | 3 minutes |
| **Recordings folder** | Where recordings go. An hour of HD takes about 8 GB | `recordings` in the data folder |
| **Keep free** | Recordings don't start, or stop, when the disk has less than this | Automatic: 5% of the disk, between 10 and 100 GB |
| **Most space for recordings** | Recordings don't start, or stop, once they take this much | Automatic: all the disk has beyond **Keep free**. On the data folder's disk, half of its free space, counting what recordings already take |
| **Delete recordings after** | 7 days to a year. Recordings someone keeps stay | Never |
| **Make room for new recordings** | Deletes watched recordings, then the oldest, when space runs short | Off |

## Users

**Add user** opens this form with two kinds: **Regular account**, with a
password, and **Managed profile**, without one. The tabs are **Profile**,
**Access** and **Devices**.

| Setting | What it does | Default |
|---|---|---|
| **Username** | The name to sign in with. Chosen when the account is made | None |
| **Display name** | Shown in menus and the profile switcher | None |
| **Password**, **New password** | Sets the password. On a managed profile, it makes a regular account of it | None |
| **Administrator** | Can manage libraries, users and the server. Regular accounts only | Off |
| **Member of this home** | Shows the person in "Who's watching?", and counts them among Live TV's **Home users** | On. Off for people who joined by invitation |
| **Disabled** | They can't sign in or play anything | Off |
| **Profile PIN** | 4 to 8 digits, asked for when switching to the profile | None |
| **Two-step sign-in → Turn off** | For someone who lost their phone and their recovery codes. Shown when they use it | |
| **Libraries** | All libraries, or only some | All libraries |
| **Age limit** | No limit, or by rating, age or birthday | No limit |
| **Exceptions** | Labels whose titles always or never show | None |
| **Requests** | May ask for an administrator to approve, may ask and be approved as asked, or may not ask | May ask. Managed profiles and people with an age limit: may not |
| **Devices → Sign out everywhere** | Signs the person out on every device. The same tab signs out one app at a time | |

See [People and profiles](../server/people.md) and
[Kids and age limits](../server/age-limits.md).

## Invitations

**New invitation** opens this form. **Create link** then shows the link to send.

| Setting | What it does | Default |
|---|---|---|
| **Link expires** | After 1, 7 or 30 days, or never | 7 days |
| **Number of sign-ups** | How many people can use the link, up to 1,000 | 1 |
| **Note** | A reminder for administrators, such as who the link is for | None |
| **Libraries** | What the new accounts see | All libraries |
| **Age limit** | No limit, or by rating or age | No limit |
| **Exceptions** | Labels whose titles always or never show | None |

## Requests

| Setting | What it does | Default |
|---|---|---|
| **Take requests** | Lets people ask for movies and shows you don't have. Needs a TMDB key | Off |
| **Movies per 7 days** | How many each account may ask for. Administrators have no limit | 0, no limit |
| **Seasons per 7 days** | The same for shows, counted in seasons | 0, no limit |

Radarr and Sonarr have a section each. The rows below **API key** show once you
type an address and choose **Connect**.

| Setting | What it does | Default |
|---|---|---|
| **Address** | Where Pley reaches it, such as `http://localhost:7878` | None |
| **API key** | From its Settings, General, Security | None |
| **Quality profile** | Needed before you can approve a request | None chosen |
| **Root folder** | Needed before you can approve a request | None chosen |
| **Minimum availability** | Radarr: when it may take a release. Announced, In cinemas or Released | Released |
| **Language profile** | Sonarr 3 only | Sonarr's first |
| **Anime quality profile** | For titles TMDB counts as anime | The quality profile above |
| **Anime root folder** | The same | The root folder above |
| **Season folders** | Sonarr: a folder for each season | On |
| **Search when added** | Looks for the title as soon as it is approved | On |

See [Requests](../watch/requests.md) and
[Radarr and Sonarr](../integrations/radarr-sonarr.md).

## Server

### General

| Setting | What it does | Default |
|---|---|---|
| **Server name** | Shown on the sign-in screen and in apps | The one picked in setup |
| **Pley's language** | For new people and devices | The one picked in setup |
| **Date format**, **Time format** | How dates and times look | Automatic (each device's own) |
| **Country** | Used for age ratings, age limits and Discover's **Coming to cinemas** | The one picked in setup |

### Library scanning

| Setting | What it does | Default |
|---|---|---|
| **Watch folders for changes** | Picks up new, changed and deleted files by itself | On |
| **Detect intros and credits** | Compares episodes' sound to offer **Skip Intro** and **Skip Credits** | On |
| **Seek previews** | The thumbnails above the seek bar | On |
| **Previews for whole libraries** | Makes them after each scan, instead of when a title is first opened | On |
| **.strm files** | Lists `.strm` files and plays the web addresses in them | Off |
| **Preload media info from .strm files** | Asks each address for its tracks and length after a scan. Shown with **.strm files** on | Off |
| **When library work runs** | When Pley looks for intros and makes previews: Automatically, Between set hours (in the server's time, 1 to 7 at first), or Whenever nothing plays | Automatically |
| **Wait for other programs** | Pauses library work while other programs use over 25%, 50% or 75% of the processor. Or never | When they use over 50% |
| **Periodic scan interval** | Minutes between scans of every library. 0 turns them off | 360 |

### Sign-in

| Setting | What it does | Default |
|---|---|---|
| **Require two-step sign-in** | Everyone with a password needs an authenticator app. Turn it on for your own account first. Saving signs out those who haven't set it up | Off |

See [Security](../server/security.md#require-two-step-sign-in).

### Apps

| Setting | What it does | Default |
|---|---|---|
| **Apps by other publishers** | Lets people allow apps that aren't Pley's own. Turning it off signs those apps out | Off |

## Metadata

| Setting | What it does | Default |
|---|---|---|
| **TMDB API key** | Posters, summaries and matches for movies. Also needed for requests, collections and **Fix match…** | None |
| **TV shows** | Automatic, TMDB, TheTVDB or TVmaze. Automatic uses TMDB when it has a key, else TheTVDB. A change fetches every show again | Automatic |
| **TheTVDB API key** | Your own key, used instead of Pley's. Shown only if you saved one before | Pley's |
| **TheTVDB PIN** | For subscribers to TheTVDB | None |
| **Titles and summaries** | Their language, from TMDB and TheTVDB. TVmaze is in English | The one picked in setup |
| **NFO files** | Reads `.nfo` files next to movies and shows. A change scans every library | On |
| **Music metadata** | Genres, dates and missing covers from MusicBrainz | On |
| **fanart.tv API key** | Artists' pictures and backgrounds | None |
| **Audiobook metadata** | Summaries, years and covers from Open Library and Audnexus | On |
| **Use TheIntroDB** | Asks TheIntroDB for the times of intros and credits before Pley looks for them itself. Needs **Detect intros and credits** | Off |
| **API key** (TheIntroDB) | Raises the limit from 5,000 to 100,000 lookups a day | None |
| **OpenSubtitles API key** | Turns on **Find subtitles…** in the player | None |
| **OpenSubtitles account** | Counts downloads against your account's larger daily quota | None |

See [Metadata and artwork](../libraries/metadata.md) for where to get each key.

## Transcoder

| Setting | What it does | Default |
|---|---|---|
| **Transcode folder** | Where converted video is kept while it plays. Changes at the next start | `transcode` in the data folder |
| **Hardware acceleration** | The encoder: Automatic, NVIDIA NVENC, Intel Quick Sync, AMD AMF, VAAPI (Linux), VideoToolbox (macOS), Rockchip MPP (Linux) or Software only | Automatic |
| **Hardware decoding** | Decodes on the graphics card when it can | On |
| **Software encoder preset** | Automatic, or `ultrafast` to `medium`. Faster ones use less processor and make larger files | Automatic (adapts to load) |
| **HDR tone mapping** | How HDR becomes SDR: Automatic, libplacebo, OpenCL, zscale or Disabled | Automatic |
| **Allow video transcoding** | Lets Pley convert video. When it's off, Pley converts only sound, and a video that needs converting doesn't start | On |
| **Max simultaneous video transcodes** | How many videos are converted at once. The next one is refused | 4 |
| **Max simultaneous total transcodes** | Those, and plays that convert only the sound or the container. From 1 to 64, but the transcoder itself stops at 8 unless [its limit](configuration.md#ffmpeg-and-the-transcoder) is raised | 4 |
| **Throttle transcodes** | Converts at playing speed once a buffer is ready | On |
| **Transcode in memory** | Keeps converted video in memory where there is room (Linux) | On |

See [Hardware transcoding](../server/transcoding.md).

## Network

In Docker, the container sets **Listen on** and **Port**, so they can't be changed
here. A port you give one of the APIs must be published by the container too.

| Setting | What it does | Default |
|---|---|---|
| **Listen on** | Only this computer, This computer and the networks chosen, or Every network | Every network. The Windows installer picks Only this computer unless you choose otherwise |
| **Port** | The web app's and the apps' port | 7539 |
| **Jellyfin-compatible API** | For Jellyfin apps. On Pley's port, or one of its own (Jellyfin's is 8096) | On, on Pley's port |
| **Plex-compatible API** | For tools such as Kometa and Tautulli. On Pley's port, or one of its own (Plex's is 32400) | On, on Pley's port |
| **Found by the Pley apps** | Apps on your network find the server by themselves | On |
| **Found by Apple's devices (Bonjour)** | Announces the server to Apple's devices | Off, unless you turned it on in setup, which suggests it. Off on Docker's own network |
| **Host name** | The `.local` name for Bonjour | `pley-` and a code |
| **Announced on** | The networks Bonjour is used on. Tailscale's only when chosen | Every network Pley listens on |
| **Cast to Google Cast and AirPlay devices** | Lists those devices under **Play on…**, and plays on them | Off |
| **AirPlay devices** | The ones paired with the server, with **Forget** for each | None |
| **Reached through a reverse proxy** | Addresses with a port, for a proxy that leaves the port out. Up to 16 | None |

**Listening now**, at the end of the page, lists the addresses Pley answers on. See
[Reverse proxies and HTTPS](../server/reverse-proxy.md) and
[Casting and remote control](../watch/casting-and-remote.md).

## Troubleshooting

| Section | What it shows and does |
|---|---|
| **Health** | Problems found, often with a link to the page that fixes them. **Check again** also looks into the library folders |
| **Recent plays** | The last 30 plays since Pley started, and why each was converted or didn't start |
| **Log** | The server's log, by **Level** or search, with a download |
| **Debug log** | Writes more to the log for 30 minutes |
| **Create report** | A summary to share when you [ask for help](../troubleshooting.md#ask-for-help) |

What Pley reads before it starts, such as `PLEY_BIND` and the data folder, is in
[Configuration file](configuration.md).

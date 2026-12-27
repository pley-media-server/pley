# Dashboard and logs

See who is watching and how, check the server's health, and read its log. Only
administrators can open these pages, in the web and desktop apps. The Android
phone app has the Dashboard too, under **Me → Manage server**.

## See who is watching

Open **Settings → Dashboard**. **Now playing** has a card for everything that
plays, with the person, the device and how the video reaches them:

| On the card | What it means |
|---|---|
| **Direct Play** | The file is sent as it is |
| **Remux** | The video is sent as it is, in a container the player can read. The sound may be converted. The player calls this **Direct stream** |
| **Transcode** | The video is converted, which takes the most work |

A conversion also shows what does the work:

| Badge | What it means |
|---|---|
| **GPU** | The graphics card does all of it |
| **Hybrid** | The graphics card does part, the processor the rest |
| **CPU** | The processor does all of it |
| **Copy** | The video isn't converted |

![Now playing on the Dashboard: one movie plays directly, and another is converted on the graphics card](../../images/guide/now-playing.webp)

If you have a graphics card and see **CPU**, read
[Hardware transcoding](transcoding.md#if-it-doesnt-work). To learn why a video is
converted, read [Playback and quality](../watch/playback.md#see-how-a-video-plays).

## Stop a stream

1. On the card, choose **Stop**.
2. Type a **Message** if you want one. It appears on the person's screen. The
   field is there only when they watch in one of Pley's own apps.
3. Choose **Stop** again.

The video stops right away. The person can start it again: to keep someone out,
[disable their account](people.md#disable-or-delete-someone).

## Check the server's load and disk space

Below what's playing, the Dashboard shows:

- the processor and memory over the last five minutes, for Pley and for the
  whole computer, and how much Pley sends over the network
- **Recently played**, for everyone
- library scans, the search for intros and credits, and seek previews being
  made, with what they wait for
- **Storage**: how much space Pley's pictures, previews and cache take

**Clean up**, under **Storage**, deletes pictures and previews that nothing uses
and old cache files. Pley also does this every day by itself. **Back up now**
saves a copy of the database: see [Back up and restore Pley](backups.md).

## Check the server's health

Open **Settings → Troubleshooting**. **Health** checks the database, the disk
space, the library folders, the backups, video conversion and more. Anything
that needs you is at the top as a **Problem** or a **Warning**, often with a link
to the setting that fixes it. A **Note** is worth knowing and may be fine as it is.
The checks that passed are under **Fine**.

![Health on the Troubleshooting page, with one warning at the top and the checks that passed under Fine](../../images/guide/health.webp)

Choose **Check again** after you fix something. It also looks into every library
folder, which finds a drive that isn't connected.

**Recent plays**, below, lists the last 30 plays since Pley started: how each
one played, why it was converted, and the error if it didn't start. "It
converts more slowly than it plays" means the server is too slow for that
video: see [Playback problems](../troubleshooting/playback.md).

## Read the log

The log is at the bottom of **Settings → Troubleshooting**.

- Choose **Warnings and errors** to see only what went wrong, or type in
  **Search the log**.
- **Load older** goes further back.
- **Debug log** writes more detail for 30 minutes, then turns itself off. Turn it
  on, then do again what went wrong.

If Pley doesn't start, read the log on the server:

| Pley runs on | Where the log is |
|---|---|
| Docker | `docker logs pley` |
| Unraid | The **Docker** tab, Pley's icon, then **Logs** |
| Synology, the package | `/var/packages/pley/var/logs/pley.log`, over [SSH](../install/synology.md#use-ssh) |
| Synology, Container Manager | The container's **Log** in Container Manager |
| Windows | **Pley Media Server logs** in the Start menu |
| Mac | `~/Library/Application Support/pley/logs/pley.log` |
| Linux, as a service | `sudo journalctl -u pley` |
| Any of them | `logs/pley.log` in the [data folder](../reference/data-folder.md#where-it-is) |

> [!WARNING]
> The whole log names people, titles and addresses. To ask for help in public,
> share a report instead.

## Make a report to share

**Create report**, on the same page, gathers what others need to help you. It
leaves out the keys, addresses and account names that Pley knows, and you choose
who gets it. See [Ask for help](../troubleshooting.md#ask-for-help) for the steps.

## If it doesn't work

| What you see | What to do |
|---|---|
| There's no **Settings** or **Dashboard** | Your account isn't an administrator. Ask the person who runs the server |
| **Manage server** asks you to sign in again on Android | Sign in with the phone's browser and tick **Manage the server**. A sign-in with a code can't allow it |
| **Transcoder** says **Unavailable** | Nothing can be converted until it answers. Look at **Transcoder** under **Health**, then [restart Pley](backups.md#stop-start-or-restart-pley) |
| Pley doesn't say there's an update | It never does. See [Updating](../install/updating.md) |

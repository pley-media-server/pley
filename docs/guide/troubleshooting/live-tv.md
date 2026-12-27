# Live TV problems

Fix channels that don't start, a guide that is empty or wrong, and recordings
that fail. Most fixes are in **Settings → Live TV**, which only administrators
have, in the web app or the desktop app.

## A channel doesn't start

Try another channel first. If that one plays, the problem is with the channel or
the provider.

1. Find the reason. Pley says it after the channel's name. If the web app says only
   **The server answered 503**, an administrator finds it in **Settings →
   Troubleshooting → Log**, on the line with **connection broke**.
2. With **the provider doesn't have this channel now (404)** or **the provider sent
   nothing**, the channel is down at the source.
3. With **the provider refused it**, the account has expired, or its
   connections are in use in another app. **Settings → Live TV → Sources** shows
   when an Xtream Codes account expires.
4. If the channel plays in another player, edit the source and open **Advanced**.
   Set **User agent** to that player's, such as `VLC/3.0.20 LibVLC/3.0.20` for
   VLC. Some providers refuse apps they don't know.
5. If no channel starts, look at **Transcoder** in **Settings → Troubleshooting →
   Health**.

Pley can't play channels sent as encrypted HLS or as fragmented MP4.

## "All connections are in use"

The provider lets the account play a number of channels at once. See
[How many people can watch at once](../live-tv.md#how-many-people-can-watch-at-once).

- **To watch now:** open one of the channels already playing, which takes no extra
  connection, or choose **Watch here instead** if it is offered. Administrators can
  stop a channel under **Settings → Live TV → Sources → Watching now**.
- **If your plan allows more:** edit the source and raise **Connections**. An M3U
  playlist starts at 1, whatever your plan has.
- **If you have a second source with the same channels:** turn on **When it's
  full, play its channels on another source** on both. The channel needs the same
  guide channel on each.

An HDHomeRun has as many connections as tuners. **no tuner is free** means that
another app uses them.

## Channels have no programs

| Which channels | What to do |
|---|---|
| All of a source | Edit the source and put your provider's XMLTV address in **Guide (XMLTV)**. Many M3U playlists don't name one. If your provider has none, [use another guide](../live-tv/channels-and-guide.md#use-your-own-xmltv-guide) |
| Some of them | [Choose each one's guide channel](../live-tv/channels-and-guide.md#fix-a-channel-without-a-guide) |

Then choose **Read again now** on the source. If reading fails, the source shows
the reason after **Guide:**.

## Programs show at the wrong time

1. Check the clock and time zone of the device you watch on.
2. If every channel is off by the same number of hours, the guide gives its times
   without a time zone, and Pley reads them as UTC. Pley has no setting that
   shifts them. Ask the provider for a guide with time zones
   (`20260314200000 +0100`), or
   [use another one](../live-tv/channels-and-guide.md#use-your-own-xmltv-guide).
3. If only one channel is off, it has the guide of another region. Give it the
   right **Guide channel** in **Settings → Live TV → Channels**.

## A channel is missing

In **Settings → Live TV → Channels**, search for it with the second list on
**Shown and hidden**.

- **It is hidden:** tick it and choose **Show**. If its whole group is hidden,
  turn the group on in **Groups**.
- **It is offline:** it didn't play when Pley last tried. Pley tries again every
  few hours. Choose **Offline** in that list to see all of these. To show them in the
  apps anyway, turn off **Options → Leave out channels that don't play**.
- **It isn't there:** choose **Read again now** on the source. Pley leaves out
  the movies and series in a playlist, and channels an HDHomeRun marks as copy
  protected.

## Live TV isn't there for someone

Someone without access has no **Live TV** in the menu, or sees **Live TV isn't
open to this account**. In **Settings → Live TV → Options**, check:

1. **Open to**. **Home users** leaves out people who aren't
   [members of the home](../server/people.md#profile-or-account), such as friends.
2. The person's own line under **People**.
3. **Profiles with an age limit**, which is off until you turn it on.

## A channel stutters or shows jagged lines

- **Jagged lines on movement:** check that **Options → Deinterlace** is still on.
- **Pauses on every channel:** the server may be too slow to convert them. Set
  **Options → Transcoded channels** to **720p**, or see
  [Hardware transcoding](../server/transcoding.md).
- **Pauses on one channel:** the provider sends it too slowly. Compare it with
  another player.

## An HDHomeRun isn't found, or has no channels

1. Scan for channels in the HDHomeRun's own app first. Pley reads the list from
   the device.
2. In **Settings → Live TV → Sources**, choose **Add source**, then
   **HDHomeRun**. Type its IP address, such as `192.168.1.20`, which works where a
   name such as `hdhomerun.local` isn't found.
3. Choose **Test**. It says how many channels Pley found, or what went wrong.

## A recording failed

Open **Live TV → Recordings**. The recording gives the reason:

| Reason | What to do |
|---|---|
| **No connection was free to record it.** | Every connection was in use. See [above](#all-connections-are-in-use) |
| **Its disk was too full.** | Free some space, or lower **Keep free** in **Settings → Live TV → Recording** |
| **Recordings took the most space they're given.** | In the same place, raise **Most space for recordings** or turn on **Make room for new recordings** |
| **Parts are missing: the connection was lost, or the server restarted.** | Pley kept the rest |
| **Its channel is gone.** | The source stopped listing the channel. Record the program on another one |
| **Its folder couldn't be found: is its disk connected?**, **Its file couldn't be written.** | Connect the disk, and check that Pley may write in the folder |

If the **Recordings folder** is refused, the line below it says why. With **This
folder is inside the container, not on a mounted folder**, mount a folder of yours
there, with write access. See
[Record to another disk](../live-tv/recordings.md#record-to-another-disk).

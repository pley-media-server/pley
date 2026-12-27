# Set up Live TV

Add TV channels to Pley from your IPTV provider or from an antenna with an
HDHomeRun tuner. Only administrators can do this, in the web or desktop app. To
watch, see [Channels and the guide](live-tv/channels-and-guide.md). Pley doesn't
come with any channels.

## Add your channels

1. Open **Settings → Live TV → Sources** and choose **Add a source**.
2. Choose the kind of source and fill in its fields:

<!-- tabs -->

#### M3U playlist

- **Playlist address**: the link your provider gave you. It starts with
  `http://` or `https://` and often ends with `.m3u` or `.m3u8`, or has
  `get.php` in it.
- **Guide (XMLTV)**: the address of a TV guide, if your provider gave you one.
  Leave it empty to use the one the playlist names.
- **Connections**: how many channels your plan lets you watch at once. It's 1
  until you change it, and 0 means no limit.

Pley leaves out the playlist's movies and series, and channels whose address
doesn't start with `http`.

#### Xtream Codes

- **Server**: your provider's address with its port, such as
  `http://provider.example:8080`.
- **User name** and **Password**: those of your provider's account.
- **Guide (XMLTV)**: leave it empty for the provider's own guide.
- **Connections**: **Test** fills it in from your account.

#### HDHomeRun

- First scan for channels in HDHomeRun's own app. Pley reads the list the tuner
  has.
- **Address**: the tuner's IP address, such as `192.168.1.20`, or
  `hdhomerun.local`.
- **Guide (XMLTV)**: leave it empty for the guide that comes with the tuner. It
  is about two days long, or 14 with HDHomeRun's DVR subscription. For more,
  enter the address of another guide.

Channels with copy protection (DRM) are left out.

<!-- /tabs -->

3. Choose **Test**. It says how many channels it found. It doesn't open the guide:
   once the source is added, its card says if the guide could be read.

   ![Adding an M3U playlist, with the number of channels that Test found](../images/guide/add-source.webp)

4. Choose **Add source**.

**Live TV** appears in the menu once the channels have been read. Pley reads the
source again every day, or when you choose **Read again now**, the circling arrows on
its card.

## How many people can watch at once

Your provider or tuner limits how many channels play at the same time.
**Connections** tells Pley that limit. An HDHomeRun has as many as it has tuners.

- Everyone watching the same channel shares one connection.
- A different channel takes another one.
- A channel nobody watches gives its connection back after about 20 seconds, or a
  minute if the app was closed while it played.
- A recording takes one too, unless someone watches the same channel.

When all are in use, the next person sees which channels take them, and can watch
one of those. **Watch here instead** takes the connection of your own other
device. An administrator can take someone else's too, unless that person is an
administrator. Under **Sources**, **Watching now** shows administrators who
watches what, with a **Stop** button for each.

Don't set more connections than your plan has. Pley would open channels your
provider then refuses.

If you have two providers with the same channels, edit both and turn on **When
it's full, play its channels on another source**. It works for channels with the
same guide channel on both, and only when connections run out: it doesn't replace
a channel that breaks.

## Choose who can watch

Open **Settings → Live TV → Options**. Under **Who watches**:

1. Set **Open to**: **Everyone** (the default), **Home users** (people with
   [**Member of this home**](server/people.md#profile-or-account) on), or
   **Administrators only**.
2. To let children's profiles watch, turn on **Profiles with an age limit**. It's
   off because channels have no ratings, so Pley can't hide programs that are above
   the limit.
3. Under **People**, set someone to **Always** or **Never** to make an exception.
4. Choose **Save**.

Administrators can always watch.

## Tidy up a long channel list

Many providers send thousands of channels.
[Channels and the guide](live-tv/channels-and-guide.md#hide-channels-and-groups)
says how to hide the ones you don't want, and how to give a guide to those
without one.

To record programs, see [Record programs](live-tv/recordings.md).

## If it doesn't work

- **Test finds no channels.** Open the playlist's address in a browser. If it
  doesn't download a file, ask your provider for a new link.
- **`hdhomerun.local` isn't found.** Use the tuner's IP address. It's in
  HDHomeRun's own app or your router's list of devices.
- **A channel doesn't play, or "All connections are in use".** See
  [Live TV problems](troubleshooting/live-tv.md).

# Install Pley on Unraid

Set Pley up from its Docker template. It runs as a container that you manage in
Unraid's **Docker** tab.

## What you need

- Unraid 6.12 or newer, with Docker turned on
- A share with your movies, shows, music or audiobooks

[Requirements](../requirements.md) covers the processor, memory and disk space.

## Install

<!-- tabs -->

#### From Apps

1. Open the **Apps** tab, search for **Pley** and install it. The tab comes from
   the Community Applications plugin.
2. Set **Media** to the share that holds your media, such as `/mnt/user/media`.
3. Click **Apply**. Unraid downloads Pley and starts it.

#### Without Apps

1. Open Unraid's terminal (the `>_` icon at the top right) and paste:

   ```sh
   wget -O /boot/config/plugins/dockerMan/templates-user/my-Pley.xml \
     https://raw.githubusercontent.com/pley-media-server/pley/master/deploy/unraid/pley.xml
   ```

2. Go to **Docker → Add Container**, and under **Template** choose **Pley**.
3. Set **Media** to the share that holds your media, such as `/mnt/user/media`.
4. Click **Apply**. Unraid downloads Pley and starts it.

<!-- /tabs -->

The other settings work as they are:

| Setting | Default | What it is |
|---|---|---|
| **Web UI** | `7539` | The port browsers and apps connect to |
| **Config** | `/mnt/user/appdata/pley` | Pley's own data |
| **Media** | `/mnt/user/media` | Your media, read-only, as `/media` in Pley |
| **Recordings** | empty | A share for [Live TV recordings](#live-tv-recordings) |
| **NVIDIA GPU** | empty | See [Graphics card](#graphics-card) |
| **PUID**, **PGID** | `99`, `100` | The user and group Pley runs as: Unraid's `nobody` and `users`. Under **Show more settings** |

For a second media share, click **Add another Path, Port, Variable, Label or
Device** at the bottom of the template. Set **Config Type** to **Path**,
**Container Path** to `/media2`, **Host Path** to the share and **Access Mode** to
**Read Only**. Click **Add**, then **Apply**.

## Open Pley

1. In the **Docker** tab, click Pley's icon and choose **Logs**. Near the end is a
   line with `/setup?code=` and a code such as `ABCD-EFGH`. Note the code.
2. Click the icon again and choose **WebUI**.
3. Create the administrator account with that code, then add your libraries as in
   the [quick start](../quick-start.md#2-create-your-account). Your media is under
   `/media`, such as `/media/movies`.

In [Pley's apps](../apps.md), type the server's address, such as `192.168.1.10`. Add the port
only if you changed it, as in `192.168.1.10:8000`.

For the apps to find the server by themselves, edit the container and set
**Network Type** to **Host**. **br0** works too, and gives Pley an address of its
own to type in place of the server's. Pley can then also cast to Google Cast and
AirPlay devices, once you
[turn on casting](../watch/casting-and-remote.md#turn-on-google-cast-and-airplay)
in **Settings → Network**.

## Graphics card

A graphics card, or the graphics built into the processor, converts video much
faster. To give Pley yours, open its template: click its icon in the **Docker** tab
and choose **Edit**.

<!-- tabs -->

#### Intel or AMD

1. Check that `ls /dev/dri` in Unraid's terminal lists `renderD128`. Intel graphics
   work from the 5th generation (Broadwell) on.
2. Click **Add another Path, Port, Variable, Label or Device**.
3. Set **Config Type** to **Device**, **Name** to `GPU` and **Value** to `/dev/dri`.
4. Click **Add**, then **Apply**.

#### NVIDIA

1. Install the **Nvidia Driver** plugin from **Apps**, and restart Unraid if its
   page asks for it.
2. Copy the card's UUID (`GPU-…`) from **Settings → Nvidia Driver**.
3. Paste it in **NVIDIA GPU** in the template.
4. Turn on **Advanced View** at the top right, and add `--runtime=nvidia` to the
   end of **Extra Parameters**.
5. Click **Apply**.

<!-- /tabs -->

In Pley, **Settings → Transcoder** then lists the **Detected encoders**: names with
`vaapi`, `qsv` or `nvenc` use the graphics card.
[Hardware transcoding](../server/transcoding.md) has the settings.

## Live TV recordings

An hour of HD takes about 8 GB, and recordings go in appdata, which is often on a
small disk. To keep them on a share:

1. In the template, set **Recordings** to a folder outside your media, such as
   `/mnt/user/recordings`, and click **Apply**.
2. In Pley, open **Settings → Live TV → Recording** and turn on **Record Live TV**.
   Set **Recordings folder** to `/recordings`, then choose **Save**.
3. In the share's settings, set **Minimum free space** to more than a long
   recording takes, such as 50 GB. Unraid then uses another disk before one fills.

## Update

In the **Docker** tab, click **Check for Updates**, then **apply update** beside
Pley. Your data stays. [Updating](updating.md) covers the apps, and going back to an
older version.

## Where the data is

In `/mnt/user/appdata/pley`, unless you changed **Config**. To save a copy, see
[Back up and restore Pley](../server/backups.md).

## Uninstall

In the **Docker** tab, click Pley's icon and choose **Remove**. To delete your
accounts, libraries and watch history too, delete `/mnt/user/appdata/pley`. Your
media files stay.

## If it doesn't work

- **`unknown or invalid runtime name: nvidia`.** Install the Nvidia Driver plugin,
  or remove `--runtime=nvidia` from **Extra Parameters**.
- **`error gathering device information` for `/dev/dri`.** The server has no Intel or
  AMD graphics. Remove the device from the template.
- **A library stays empty.** User 99 can't read the share. **Tools → New
  Permissions** resets a share to Unraid's defaults.
- **The log says `can't use the GPU`.** Run the `chmod` command it gives, in Unraid's
  terminal.

For a lost password, see
[You forgot your password](../troubleshooting/connection.md#you-forgot-your-password).
For anything else, see [Find your problem](../troubleshooting.md).

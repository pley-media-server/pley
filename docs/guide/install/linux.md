# Install Pley on Linux

Run the Pley server as a systemd service, with a user of its own and the FFmpeg
you install. [Docker](docker.md) is less work: Pley's image brings FFmpeg and the
graphics drivers. To watch from a server that already runs, get the
[desktop app](../apps/desktop.md) instead.

## What you need

- Linux with systemd, on x86-64 or 64-bit ARM (a Raspberry Pi with a 64-bit
  system, for example), as recent as Ubuntu 22.04
- An account that can use `sudo`
- FFmpeg 7.1 or newer, which Pley converts video with. 9 is best

[Requirements](../requirements.md) covers the processor, memory and disk space.

## Install

### Get FFmpeg

Run `ffmpeg -version`. If it says 7.1 or newer, go on to the next section.

If the command isn't there, install your distribution's `ffmpeg` package and
look again. Debian 12 and Ubuntu 24.04 have an older FFmpeg. There, download the
`.deb` for your release from
[jellyfin-ffmpeg](https://github.com/jellyfin/jellyfin-ffmpeg/releases)
(`noble` is Ubuntu 24.04, `bookworm` is Debian 12, `amd64` is x86-64) and install
it from the folder it's in:

```sh
sudo apt install ./jellyfin-ffmpeg*.deb
```

### Install the service

1. On the [download page](https://pley.media/download), get
   `pley-server-<version>-linux-x86_64.tar.gz`, or `linux-arm64` on ARM. On a
   server without a browser, copy the file's link and run `curl -LO <link>`.
2. Extract it and go to its folder, with the name of your file:

   ```sh
   tar -xzf pley-server-<version>-linux-x86_64.tar.gz
   cd pley-server-<version>-linux-x86_64
   ```

3. Install the programs and the service, with a user named `pley`:

   ```sh
   sudo useradd --system --user-group --home-dir /var/lib/pley --shell /usr/sbin/nologin pley
   sudo install -m755 pley pley-transcoder /usr/local/bin/
   sudo cp pley.service /etc/systemd/system/
   sudo systemctl daemon-reload
   ```

4. With jellyfin-ffmpeg only, run `sudo systemctl edit pley` and add these lines
   where the file says to:

   ```ini title="override.conf"
   [Service]
   Environment=PLEY_FFMPEG=/usr/lib/jellyfin-ffmpeg/ffmpeg
   Environment=PLEY_FFPROBE=/usr/lib/jellyfin-ffmpeg/ffprobe
   ```

5. Start Pley. It then starts with the computer too:

   ```sh
   sudo systemctl enable --now pley
   ```

On a desktop with your distribution's FFmpeg, you can run `./pley` in the
extracted folder instead of steps 3 to 5. The browser opens on setup, and Pley
shows an icon in the tray (GNOME needs the AppIndicator extension). Turn on
**Start Pley at login** in its menu. Pley then runs as you, and keeps its data in
`~/.local/share/pley`.

### Let Pley read your media

The user `pley` must be able to read your media and open every folder above it.
Try it with your own path:

```sh
sudo -u pley ls /srv/media/movies
```

If that says `Permission denied`, add `pley` to the group that owns the folder
(the fourth column of `ls -ld /srv/media/movies`):

```sh
sudo usermod -aG <group> pley
sudo systemctl restart pley
```

## Open Pley

Pley writes a link with a one-time setup code in its log:

```sh
sudo journalctl -u pley --no-pager | grep 'setup?code=' | tail -1
```

Open the link. On another computer, put the server's address in place of
`localhost`, such as `http://192.168.1.10:7539/setup?code=ABCD-EFGH`. Create the
administrator account, then add your libraries as in the
[quick start](../quick-start.md#2-create-your-account).

- **On this computer:** go to `http://localhost:7539`.
- **On other devices:** go to `http://192.168.1.10:7539`, with your server's
  address. `hostname -I` shows it.

In [Pley's apps](../apps.md), type the server's address, such as `192.168.1.10`. Add the port
only if you changed it, as in `192.168.1.10:8000`.

## Firewall

If the server has a firewall, let in TCP 7539, and UDP 7539 for the Pley apps to
find it:

<!-- tabs -->

#### ufw

```sh
sudo ufw allow 7539
```

#### firewalld

```sh
sudo firewall-cmd --permanent --add-port=7539/tcp --add-port=7539/udp
sudo firewall-cmd --reload
```

<!-- /tabs -->

To cast to Google Cast and AirPlay devices, more has to get in from your home
network: see
[Turn on Google Cast and AirPlay](../watch/casting-and-remote.md#turn-on-google-cast-and-airplay).

## Graphics card

A graphics card, or the graphics built into the processor, converts video much
faster. To let Pley use yours, install its driver. The packages are named as in
Debian and Ubuntu.

| Graphics card | Packages |
|---|---|
| Intel | `intel-media-va-driver-non-free` (on Debian, from its `non-free` section), `mesa-vulkan-drivers`, and for Quick Sync `libmfx-gen1.2` (11th generation or newer) or `libmfx1` (older) |
| AMD | `mesa-va-drivers`, `mesa-vulkan-drivers` |
| NVIDIA | NVIDIA's own driver, and nothing else to do |

For Intel and AMD, run `sudo systemctl edit pley` and add:

```ini title="override.conf"
[Service]
SupplementaryGroups=render video
```

Then run `sudo systemctl restart pley`, and
[check that Pley uses the card](../server/transcoding.md#check-that-its-used). For
Rockchip boards, see the
[deployment notes](../../../deploy/linux/README.md#hardware-transcoding).

## Update

Get and extract the new version as you did the first one. In its folder:

```sh
sudo install -m755 pley pley-transcoder /usr/local/bin/
sudo cp pley.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl restart pley
```

Your data stays, and what you added with `systemctl edit`. Changes made in
`pley.service` itself are replaced. [Updating](updating.md) covers the apps, and
going back to an older version.

## Where the data is

In `/var/lib/pley`, which only `pley` and root can open. To save a copy, see
[Back up and restore Pley](../server/backups.md).

The service can't write anywhere else. To record Live TV to another disk, see
[Record to another disk](../live-tv/recordings.md#record-to-another-disk).

## Uninstall

```sh
sudo systemctl disable --now pley
sudo rm -rf /etc/systemd/system/pley.service /etc/systemd/system/pley.service.d
sudo rm /usr/local/bin/pley /usr/local/bin/pley-transcoder
sudo systemctl daemon-reload
```

To delete your accounts, libraries and watch history too, and the user `pley`:

```sh
sudo rm -r /var/lib/pley
sudo userdel pley
```

Your media files stay.

## If it doesn't work

- **Pley doesn't start.** `sudo journalctl -u pley -n 50` shows why.
- **`cannot listen on 0.0.0.0:7539`.** Another program uses the port. To give Pley
  another one, run `sudo systemctl edit pley`, add
  `Environment=PLEY_BIND=0.0.0.0:8000` under `[Service]`, and restart Pley.
- **`GLIBC_… not found`.** Your system is older than the build. On x86-64, use the
  `linux-x86_64-static` archive from
  [Pley's releases](https://github.com/pley-media-server/pley/releases). On ARM,
  use [Docker](docker.md).
- **A library stays empty.** `pley` can't read the folder. See
  [Let Pley read your media](#let-pley-read-your-media).

For a lost password, see
[You forgot your password](../troubleshooting/connection.md#you-forgot-your-password).
For anything else, see [Find your problem](../troubleshooting.md).

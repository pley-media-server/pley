# Pley's Synology package

To install, update and use Pley on a Synology NAS, follow
[Install Pley on Synology](../../docs/guide/install/synology.md), also at
[pley.media/docs/install/synology](https://pley.media/docs/install/synology). It
also covers ARM models, which run the [Docker image](../docker/README.md).

`pley-server-<version>-synology-x86_64.spk` is for DSM 7.0 or newer on a 64-bit
Intel or AMD processor. It isn't signed by Synology, and installs through Package
Center's **Manual Install**.

## How the package works

- Pley runs as DSM's package user `pley` (`conf/privilege`), never as root,
  with the data folder DSM gives packages. DSM owns the folder's lifetime: kept
  across upgrades, and deleted on uninstall only when the wizard says so
  (`WIZARD_UIFILES/uninstall_uifile`, `scripts/postuninst`).
- `conf/resource` asks DSM for the GPU's device files (`video-driver`) and
  registers the ports (`app/pley.sc`). `app/config` is the desktop icon.
- `scripts/start-stop-status` starts `pley --no-tray` with `PLEY_DATA_DIR`, and
  SynoCommunity's FFmpeg in `PLEY_FFMPEG` and `PLEY_FFPROBE` unless `pley.toml`
  names another. It waits up to 15 seconds for Pley to listen, and shows the
  setup link in Package Center until the administrator account exists. When it
  stops Pley, it gives it 30 seconds.
- `scripts/preinst` refuses to install without an FFmpeg package.
- The programs are the static Linux build (`x86_64-unknown-linux-musl`), so DSM's
  C library doesn't matter. The same build is published as
  `pley-server-<version>-linux-x86_64-static.tar.gz`.

**Why it brings no FFmpeg.** DSM's C library is older than the one an FFmpeg for
other Linux systems needs, so those don't run on it. SynoCommunity builds one for
DSM (the `ffmpeg7` and `ffmpeg8` packages, named **FFmpeg 7** and **FFmpeg 8** in
Package Center), which uses the NAS's GPU with SynoCommunity's **SynoCli Video
Drivers**.

## Where things are

| What | Where |
|---|---|
| Pley's programs | `/var/packages/pley/target/bin/pley`, `pley-transcoder` |
| Data folder | `/var/packages/pley/var` (DSM's `@appdata/pley` on the volume) |
| Log, with the setup link | `/var/packages/pley/var/logs/pley.log`, rotated by Pley |
| Settings file | `/var/packages/pley/var/pley.toml` (optional: [`pley.example.toml`](../../pley.example.toml)) |
| FFmpeg | SynoCommunity's, in `/var/packages/ffmpeg8/target/bin` or `ffmpeg7` (the newest installed). `ffmpeg` and `ffprobe` in `pley.toml` pick another |

## Ports

The package registers two entries for DSM's firewall, in **Select from a list of
built-in applications**:

| Entry | Ports |
|---|---|
| **Pley** | TCP 7539 for the web app and the apps, UDP 7539 for the apps to find the server |
| **Pley (Bonjour)** | UDP 5353, for Apple's apps to find it once Bonjour is on in **Settings → Network** |

Anything else needs a rule of its own, with **Custom** ports: a Plex- or
Jellyfin-compatible API on its own port (TCP 32400, 8096), and
[casting](../README.md#firewall-and-remote-access), which takes UDP ports that
Pley picks each time.

## Hardware transcoding

DSM adds the `pley` user to the group `videodriver` when the package is
installed. If Pley finds only software encoders, check over SSH that:

- `/dev/dri` has `card0` and `renderD128`. The `+` models with a Celeron or
  Pentium have an Intel GPU. The Ryzen and Xeon models don't.
- `id pley` lists `videodriver`. If it doesn't, install SynoCli Video Drivers and
  then Pley again.
- `grep encoders /var/packages/pley/var/logs/pley.log` lists `qsv` or `vaapi`.

On a DS920+ (Celeron J4125) with SynoCommunity's FFmpeg 7, Pley finds Quick Sync
and VAAPI encoders for H.264 and HEVC (10-bit included), tone maps HDR on the GPU
with libplacebo or OpenCL, and handles Dolby Vision. That GPU tone maps 4K with
libplacebo at 6 to 15 frames a second depending on quality. So a 4K HDR source
made SDR runs at the fastest quality and may still not keep up; a 1080p HDR
source is well within its reach. Detection takes half a minute on that processor,
once, when Pley first starts. The first scan of a large library is slow too:
thumbnails, chapter images and credits detection all run FFmpeg on the CPU.

Pley keeps the segments it transcodes in memory when there is room, and on disk
otherwise ([Segments in memory](../../docs/TRANSCODER.md#segments-in-memory)). A
NAS with 4 GB leaves little room beside DSM's own services, so most streams go to
disk, which works, with more disk activity. More memory helps a NAS that serves
several streams at once.

## Building and testing

```sh
scripts/build.sh --target x86_64-unknown-linux-musl --archive
scripts/build-spk.sh dist/pley-server-<version>-linux-x86_64-static
```

On a Mac, set `PLEY_ZIGBUILD=1` for the first one, which then builds with
[cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild). DSM takes only
numbers in a version, separated by `.`, `-` or `_`, so `build-spk.sh` refuses any
other.

CI builds the package around stand-in programs when this folder changes (the
`synology-package` job in `.github/workflows/server.yml`), and checks that it is
whole, that its settings parse and that its scripts pass ShellCheck.

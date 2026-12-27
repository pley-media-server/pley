# Pley server requirements

Pley Media Server runs on a home server, a NAS, a desktop computer or a small
ARM board. The processor it needs depends mostly on how often it has to convert
video. Sending a file as it is takes little.

## Supported systems

| System | What you need |
|---|---|
| [Docker](install/docker.md) | Linux on x86-64 or 64-bit ARM |
| [Unraid](install/unraid.md) | Unraid 6.12 or newer |
| [Synology](install/synology.md) | DSM 7.0 or newer, and an Intel or AMD processor |
| [Windows](install/windows.md) | Windows 10 version 1809 or newer, 64-bit |
| [macOS](install/macos.md) | Apple silicon, macOS 12 or newer |
| [Linux](install/linux.md) | x86-64 or 64-bit ARM, a system as recent as Ubuntu 22.04, and FFmpeg |

- **Raspberry Pi** and other ARM boards need a 64-bit system.
- **Synology with a 64-bit ARM processor**: use the Docker image, on models that
  have [Container Manager](install/synology.md).
- **Mac with an Intel processor**: use Docker.
- **Windows on ARM**: the Windows version runs, and converts video on the
  processor.
- **Older Linux on x86-64**: use the `linux-x86_64-static` archive from
  [Pley's releases](https://github.com/pley-media-server/pley/releases).

## Processor and memory

There is no fixed minimum. Converting a video takes a graphics card or several
fast processor cores, and about 1 GB of memory for each video converted at the
same time. Converting only the sound takes far less.

A low-power computer is enough when your devices play your files as they are. On
one that is too weak to convert video, turn off **Settings → Transcoder → Allow
video transcoding**. Pley then converts only sound, and a video that needs
converting doesn't start.

## When you need a graphics card

Pley converts a video when:

- the device or the browser can't play its format,
- someone picks a lower quality, or the connection is too slow for the file,
- subtitles made of pictures (PGS, VobSub) have to be drawn into the video.

The processor can do this work, and for a 1080p video that is often enough. Get
a graphics card, or a processor with graphics built in, if you have 4K or HDR
videos that some of your devices can't play, or several people watching away from
home. While something plays, **Settings → Dashboard** shows whether Pley converts
it, and on what.

| Graphics | Where it works |
|---|---|
| Intel, 5th generation (Broadwell) or newer | Docker, Unraid, Synology, Windows, Linux |
| AMD | Docker, Unraid, Windows, Linux |
| NVIDIA | Docker, Unraid, Windows, Linux |
| Apple silicon | macOS |
| Rockchip RK3588 and RK3568 | Docker and Linux, on a system with Rockchip's own kernel |

A Raspberry Pi converts on its processor. Docker Desktop on Windows can't give
Pley a graphics card it can use for HDR, so install
[Pley for Windows](install/windows.md) there.
[Hardware transcoding](server/transcoding.md) has the drivers and the setup.

## Disk space

Your media can be on any drive or network share the server can read. Pley only
reads it.

Pley keeps its own files in a [data folder](reference/data-folder.md). Put it on
a fast disk inside the computer. It grows with:

- the posters and backgrounds of your titles,
- the preview pictures over the seek bar, which you can turn off in **Settings →
  Server → Seek previews**,
- the videos being converted at that moment, and downloads made smaller,
- [Live TV recordings](live-tv/recordings.md), about 8 GB for an hour of HD,
  unless you choose another folder for them.

**Settings → Dashboard** shows how much the pictures, previews and backups take,
and **Settings → Troubleshooting** warns you when the disk is nearly full.

## FFmpeg

Pley converts video with FFmpeg. Most installs bring it:

| Install | FFmpeg |
|---|---|
| Docker, Unraid, Windows, macOS | Included |
| Synology | The **FFmpeg 8** or **FFmpeg 7** package from SynoCommunity |
| Linux without Docker | Yours: 9 is recommended, 8 works, and 7.1 works a little slower |

On Linux, the FFmpeg you install decides which graphics cards Pley can use and
whether it can convert Dolby Vision. If your distribution's is missing
something, install [jellyfin-ffmpeg](https://github.com/jellyfin/jellyfin-ffmpeg/releases).

## Network

Browsers and apps reach Pley on TCP port 7539. UDP port 7539 lets the apps find
the server by themselves. To use another port, change **Settings → Network →
Port**, or [the published port in Docker](install/docker.md#network). The apps
look only on 7539, so you then type the address with its port.

Pley needs the internet for posters and details, but not to play your files at
home.

# Hardware transcoding

A graphics card, or the graphics built into the processor, converts video many
times faster than the processor alone. Pley tests yours when it starts, and uses
it once its driver is in place. Only administrators can change these settings.

Pley converts a video only when the device can't play it, the quality is lowered,
or picture subtitles have to be drawn in. See
[Playback and quality](../watch/playback.md).

## Set up your graphics card

| Where Pley runs | What to do |
|---|---|
| Windows | Install the driver from Intel, AMD or NVIDIA |
| Mac with Apple silicon | Nothing |
| Docker | [Give the container the graphics card](../install/docker.md#graphics-card) |
| Unraid | [Add the graphics card to the template](../install/unraid.md#graphics-card) |
| Synology with Intel graphics | [Install **SynoCli Video Drivers**](../install/synology.md#install). If Pley was there first, [install Pley again](../install/synology.md#if-it-doesnt-work) |
| Linux | [Install the driver](../install/linux.md#graphics-card) |
| Rockchip board | See [below](#rockchip) |
| Raspberry Pi and other ARM boards | Nothing. The processor converts video |

Then [restart Pley](backups.md#stop-start-or-restart-pley).

### Rockchip

An RK3588, RK3568 or similar chip works when the system has Rockchip's own kernel:
`ls /dev/mpp_service` then finds the device. For Docker, add this to Pley in
`compose.yaml` and run `docker compose up -d`:

```yaml
    devices:
      - /dev/dri:/dev/dri
      - /dev/mpp_service:/dev/mpp_service
      - /dev/rga:/dev/rga
      - /dev/dma_heap:/dev/dma_heap
    security_opt:
      - systempaths=unconfined
      - apparmor=unconfined
```

With `docker run`, pass each one with `--device` or `--security-opt`. Leave out
the `apparmor` line if `docker info` doesn't list `apparmor`. Never set `PUID` to 0
with these options.

On these chips, converted HDR video becomes SDR, and the processor does that work. To
have the Mali GPU do it, see the
[Docker README](../../../deploy/docker/README.md#hardware-transcoding), which also
explains the risk. Without Docker, see the
[Linux notes](../../../deploy/linux/README.md#hardware-transcoding).

## Check that it's used

1. Open **Settings → Transcoder**. **Hardware acceleration** lists the **Detected
   encoders**. Names with `nvenc`, `qsv`, `amf`, `vaapi`, `videotoolbox` or `rkmpp`
   use the graphics card. `libx264` and `libx265` are the processor.

   ![Pley's Transcoder settings, with the encoder in use and the detected encoders](../../images/guide/transcoder.webp)

2. Play a video and choose a lower quality in the player.
3. Open **Settings → Dashboard**. The job under **Transcoder** says **GPU**,
   **Hybrid** (part of the work is on the processor) or **CPU**. **Copy** means that
   the video isn't converted. A **Speed** of 1.0× or more keeps up with the video.

## Choose the encoder

Leave **Hardware acceleration** on **Automatic**. It takes the first that works:
NVENC, Quick Sync, AMF, VAAPI, then Rockchip, or VideoToolbox on a Mac. The
processor comes last, and converts any video that the graphics card can't start.

With several Intel or AMD graphics cards on Linux, set the variable
`PLEY_VAAPI_DEVICE` to the one you want, such as `/dev/dri/renderD129`.
`ls -l /dev/dri/by-path` tells them apart.

## HDR to SDR

Pley turns HDR10, HLG and Dolby Vision into SDR when the screen or the app can't
show HDR. Browsers always get SDR from a converted video. In the apps, it stays HDR
if the graphics card encodes 10-bit HEVC, or if only the processor converts. Picture
subtitles drawn into the video make it SDR.

Leave **HDR tone mapping** on **Automatic**. If the page says **No tone mapper works
here**, install `mesa-vulkan-drivers` on Linux with Intel or AMD graphics.

Dolby Vision without an HDR10 layer (profile 5) needs an FFmpeg that can read it.
Pley's Docker image, Windows installer and Mac app include one. On Linux, install
[jellyfin-ffmpeg](https://github.com/jellyfin/jellyfin-ffmpeg/releases) and give its
path in the [configuration file](../reference/configuration.md#ffmpeg-and-the-transcoder).

## Limit how much Pley converts

These are in **Settings → Transcoder**, under **Load**:

- **Max simultaneous video transcodes** and **Max simultaneous total transcodes** are
  4 at first. The total also counts plays that convert only the sound or the
  container. Past a limit, a video doesn't start, and the message says that the
  server is already running its maximum.
- **Allow video transcoding**: turn it off on a weak computer. Sound is still
  converted, but videos a device can't play don't start.
- **Throttle transcodes** and **Transcode in memory**: leave both on. In Docker, the
  second needs `shm_size: 2gb`.

For more than 8 in total, also raise `transcoder_max_jobs` in the
[configuration file](../reference/configuration.md#ffmpeg-and-the-transcoder).

To convert on a faster or larger disk, choose **Change…** beside **Transcode
folder** and [restart Pley](backups.md#stop-start-or-restart-pley).

[Every setting](../reference/settings.md#transcoder) lists the rest of the page.

## Convert on another computer

A computer with a better graphics card can convert for Pley. It must see your media
under exactly the same paths as the server, such as `/srv/media/movies`.

1. Install the graphics driver on that computer. From the
   [download page](https://pley.media/download), get the server's `.tar.gz` for
   Linux or `.zip` for Windows, in the version your server has, and extract it. On
   Linux, install FFmpeg 7.1 or newer too. The `.zip` includes it.
2. Make up a token of at least 16 random characters, for example with
   `openssl rand -hex 32`.
3. In the extracted folder, start only the transcoder, with your token in place of
   `<token>`. On Linux:

   ```sh
   PLEY_TRANSCODER_TOKEN="<token>" ./pley-transcoder --listen 0.0.0.0:7540
   ```

   On Windows, in PowerShell:

   ```powershell
   $env:PLEY_TRANSCODER_TOKEN = "<token>"
   .\pley-transcoder.exe --listen 0.0.0.0:7540
   ```

   It runs until you close the window, so start it again each time that computer
   restarts.
4. If that computer has a firewall, let in TCP port 7540 from the Pley server.
5. On the Pley server, add that computer's address and the same token to
   [pley.toml](../reference/configuration.md#the-pleytoml-file):

   ```toml title="pley.toml"
   transcoder_url = "http://192.168.1.20:7540"
   transcoder_token = "<token>"
   ```

6. [Restart Pley](backups.md#stop-start-or-restart-pley). **Settings →
   Transcoder** says **External transcoder at** and the address.

This transcoder has a limit of its own,
[`--max-jobs`](../reference/configuration.md#pley-transcoder-options), 8 unless you
set it. To play Live TV recordings, it must see the recordings folder under the same
path too.

> [!WARNING]
> The two computers talk without encryption. Keep port 7540 on your home network
> or a VPN.

## If it doesn't work

| What you see | What to do |
|---|---|
| Only `libx264` and `libx265` are detected | The driver is missing, or the container wasn't given the graphics card. In Docker, `docker exec pley ls /dev/dri` should list `renderD128`, and `docker exec pley nvidia-smi` an NVIDIA card |
| The same, on Windows | Update the driver. Then run Pley's Setup again and turn off **Let the service write only in its data folder (recommended)** |
| Intel graphics show `vaapi` but no `qsv`, in Docker | Nothing, if they're older than the 11th generation. VAAPI runs the same video engine as Quick Sync |
| The log says `can't use the GPU` | Run the `chmod` command it gives, on the computer itself |
| The graphics card works for you, but not for Pley's Linux service | For Intel and AMD, add `SupplementaryGroups=render video` as in [Linux](../install/linux.md#graphics-card). For NVIDIA, run `sudo sh -c 'echo nvidia-uvm > /etc/modules-load.d/nvidia-uvm.conf'` and restart the computer |
| The Dashboard says **CPU**, but a graphics card is detected | Turn on **Hardware decoding**, and set **Hardware acceleration** to **Automatic** |

If video still stops to load, see [Playback](../troubleshooting/playback.md).

# Install Pley with Docker

Run Pley on a Linux computer or NAS from its published image. It keeps running in
the background and starts again with the computer.

[Unraid](unraid.md) and [Synology](synology.md) have pages of their own. On another
NAS that runs Docker, such as QNAP or TrueNAS, or in Portainer, use the Compose file
below. On
[Windows](windows.md), and on a [Mac with Apple silicon](macos.md), use Pley's own
installer: in Docker Desktop, Pley can't make full use of the graphics card.

## What you need

- Linux on an x86-64 or 64-bit ARM processor, or an Intel Mac with Docker Desktop.
- On Linux, [Docker Engine](https://docs.docker.com/engine/install/) with the
  Compose plugin: `docker compose version` prints a version. If Docker answers
  `permission denied`, put `sudo` before each `docker` command.
- A folder with your movies, shows, music or audiobooks.

[Requirements](../requirements.md) covers the processor, memory and disk space.

## Install

1. Run `id` in a terminal, without `sudo`. The numbers after `uid=` and `gid=` are
   your user and group, which Pley will run as.
2. In the file or the command below, put them in `PUID` and `PGID`, and replace
   `/srv/media` with the folder that holds your media. Check its spelling: Docker
   makes an empty folder for a path that doesn't exist. Pley keeps its own data in
   `/srv/pley`, which Docker creates. On a Mac, use folders under `/Users` for both.
3. Start Pley:

<!-- tabs -->

#### Docker Compose

Save this in a folder of its own:

```yaml title="compose.yaml"
services:
  pley:
    image: ghcr.io/pley-media-server/pley:latest
    container_name: pley
    restart: unless-stopped
    stop_grace_period: 30s
    shm_size: 2gb
    environment:
      PUID: 1000
      PGID: 1000
    ports:
      - "7539:7539"
    volumes:
      - /srv/pley:/config
      - /srv/media:/media:ro
```

Then run this in the same folder:

```sh
docker compose up -d
```

#### docker run

```sh
docker run -d --name pley --restart unless-stopped --stop-timeout 30 \
  -p 7539:7539 --shm-size 2g \
  -e PUID=1000 -e PGID=1000 \
  -v /srv/pley:/config \
  -v /srv/media:/media:ro \
  ghcr.io/pley-media-server/pley:latest
```

<!-- /tabs -->

The user in `PUID` or the group in `PGID` must be able to read your media.
`ls -ln /srv/media` shows the numbers of each folder's owner and group. Don't use 0
(root), except in rootless Docker, where 0 is you.

## Open Pley

1. Run `docker logs pley`. Near the end is a link with a setup code, such as
   `http://localhost:7539/setup?code=ABCD-EFGH`. If it isn't there yet, run the
   command again after a few seconds.
2. Open the link. On another computer or a phone, replace `localhost` with the
   server's address, as in `http://192.168.1.10:7539/setup?code=ABCD-EFGH`. On
   Linux, `hostname -I` shows it. Until an account exists, each start makes a new
   code: use the newest link.
3. Create the administrator account, then add your libraries as in the
   [quick start](../quick-start.md#2-create-your-account). Your media is under
   `/media`, such as `/media/movies`.

In [Pley's apps](../apps.md), type the server's address, such as `192.168.1.10`. Add the port
only if you changed it, as in `192.168.1.10:8000`.

## Media folders

Pley sees only the folders you mount, under their names in the container:
`/srv/media/movies` on the computer is `/media/movies` in Pley. For another disk,
add a line under `volumes` (or another `-v` option) and start Pley again. Then
[add the folder to a library](../libraries.md#add-a-library).

```yaml
      - /mnt/disk2/shows:/shows:ro
```

`:ro` mounts the folder read-only, which is all Pley needs. When you move media to
another disk, change only the left side, and your libraries stay as they are.

Live TV recordings need a folder that Pley can write in: see
[Record to another disk](../live-tv/recordings.md#record-to-another-disk).

## Graphics card

A graphics card, or the graphics built into the processor, converts video much
faster. To let Pley use yours:

<!-- tabs -->

#### Intel or AMD

`ls /dev/dri` on the computer should list `renderD128`. Intel graphics work from
the 5th generation (Broadwell) on. In `compose.yaml`, add under `pley:`

```yaml
    devices:
      - /dev/dri:/dev/dri
```

With `docker run`, add `--device /dev/dri`.

#### NVIDIA

Install NVIDIA's driver and the
[NVIDIA Container Toolkit](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/install-guide.html)
on the computer first. In `compose.yaml`, add under `pley:`

```yaml
    deploy:
      resources:
        reservations:
          devices:
            - driver: nvidia
              count: all
              capabilities: [gpu, video, compute, utility, graphics]
```

With `docker run`, add `--gpus all`.

#### Rockchip

Add the devices and security options listed under
[Rockchip](../server/transcoding.md#rockchip). With `docker run`, pass each one
with `--device` or `--security-opt`.

<!-- /tabs -->

Run `docker compose up -d` again, or replace the container as in [Update](#update).
**Settings → Transcoder** then lists the **Detected encoders**: names with `vaapi`,
`qsv`, `nvenc` or `rkmpp` use the graphics card.

## Network

On Linux, the container can use the computer's own network instead of a published
port. Do this if you want the apps to find the server by themselves, or to
[cast to Google Cast and AirPlay devices](../watch/casting-and-remote.md#turn-on-google-cast-and-airplay).

1. In `compose.yaml`, replace `ports:` and the line below it with
   `network_mode: host`. With `docker run`, replace `-p 7539:7539` with
   `--network host`.
2. If the computer has a firewall, let in TCP and UDP port 7539. Casting needs every
   UDP port, from your home network only.

To use another port, change the first number under `ports:`, as in `"8000:7539"`.
On the host network, set the variable `PLEY_BIND` to `0.0.0.0:8000` instead.

> [!WARNING]
> Docker opens published ports past ufw and firewalld, so a firewall rule doesn't
> close port 7539. To let only a reverse proxy reach Pley, see
> [Close Pley's own port](../server/reverse-proxy.md#close-pleys-own-port).

## Update

<!-- tabs -->

#### Docker Compose

In the folder with `compose.yaml`:

```sh
docker compose pull && docker compose up -d
```

#### docker run

```sh
docker pull ghcr.io/pley-media-server/pley:latest
docker stop pley && docker rm pley
```

Then run the command from [Install](#install) again, with the same options.

<!-- /tabs -->

Your data stays. [Updating](updating.md) covers the apps, and going back to an older
version.

## Where the data is

In `/srv/pley`, the folder mounted as `/config`. To save a copy, see
[Back up and restore Pley](../server/backups.md).

## Uninstall

Run `docker compose down` in the folder with `compose.yaml`, or
`docker stop pley && docker rm pley`. To delete your accounts, libraries and watch
history too, delete `/srv/pley`. Your media files stay.

## If it doesn't work

- **A library stays empty, or Pley can't open a folder.** Choose the container's
  folder (`/media/movies`), and check the path on the left of `:/media`. The user in
  `PUID` or the group in `PGID` must be able to read it.
- **On Fedora or RHEL, Pley can't open any folder.** SELinux may be blocking it. Add
  `security_opt: ["label=disable"]` to the service in `compose.yaml`.
- **`port is already allocated`.** Something else uses port 7539:
  [use another](#network).
- **The log says `can't use the GPU`.** Run the `chmod` command it gives, on the
  computer.
- **No graphics encoder is detected.** `docker exec pley ls /dev/dri` should list
  `renderD128`, and for NVIDIA `docker exec pley nvidia-smi` the card. If they
  don't, the container was started without the card.

For a lost password, see
[You forgot your password](../troubleshooting/connection.md#you-forgot-your-password).
For anything else, see [Find your problem](../troubleshooting.md).

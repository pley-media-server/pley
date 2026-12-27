# Install Pley on Synology

Install Pley from Package Center on a NAS with an Intel or AMD processor, or run
it in Container Manager on an ARM model.

## What you need

| Your NAS | Use |
|---|---|
| Intel or AMD processor (64-bit), DSM 7.0 or newer | The package. On models with Intel graphics, such as the DS920+ and DS224+, the graphics convert video |
| 64-bit ARM processor, DSM 7.2 or newer, with **Container Manager** in Package Center | Container Manager. The processor converts video |

**Control Panel → Info Center** shows the processor and the DSM version. You also
need a DSM administrator account and a shared folder with your media.
[Requirements](../requirements.md) covers the memory and disk space.

## Install

<!-- tabs -->

#### Package

1. In Package Center, open **Settings → Package Sources → Add**. Enter
   `SynoCommunity` as the name and `https://packages.synocommunity.com` as the
   location.
2. Under **Community**, install **FFmpeg 8**, which Pley uses to read and convert
   video. On a model with Intel graphics, install **SynoCli Video Drivers** too.
   Accept DSM's warning about packages that don't come from Synology.
3. Download the Synology package, `pley-server-<version>-synology-x86_64.spk`, from
   the [download page](https://pley.media/download).
4. In Package Center, choose **Manual Install** and pick the file. Accept the same
   warning, and keep **Run after installation** ticked. When Pley starts, Package
   Center shows a setup link: keep it for [Open Pley](#open-pley).
5. In **Control Panel → Shared Folder**, edit the folder that holds your media.
   Under **Permissions**, choose **System internal user**, give `pley` **Read
   only** and save. Do this for each media folder.

#### Container Manager

1. Install **Container Manager** from Package Center.
2. In File Station, open the `docker` shared folder. Make a folder `pley`, and in
   it a folder `config`.
3. [Connect over SSH](#use-ssh) and run `id`. The numbers after `uid=` and `gid=`
   are your user and group, which Pley will run as.
4. In Container Manager, choose **Project → Create**. Name the project `pley`, set
   its path to `/docker/pley`, choose **Create docker-compose.yml** and paste:

   ```yaml title="docker-compose.yml"
   services:
     pley:
       image: ghcr.io/pley-media-server/pley:latest
       container_name: pley
       restart: unless-stopped
       stop_grace_period: 30s
       shm_size: 2gb
       environment:
         PUID: 1026
         PGID: 100
       ports:
         - "7539:7539"
       volumes:
         - /volume1/docker/pley/config:/config
         - /volume1/video:/media:ro
   ```

5. Replace `1026` and `100` with your numbers, and `/volume1/video` with your media
   folder. Pley mounts it read-only, as `/media`. Then finish the steps to start the
   project.

<!-- /tabs -->

## Open Pley

1. Open the setup link, such as `http://192.168.1.10:7539/setup?code=ABCD-EFGH`.
   If you no longer have the package's link, stop Pley in Package Center and run
   it again to see a new one. In Container Manager, the link is in the
   container's log: replace `localhost` in it with your NAS's address.
2. Create the administrator account, then add your libraries as in the
   [quick start](../quick-start.md#2-create-your-account). With the package, your
   media is under `/volume1`, such as `/volume1/video/movies`. In Container Manager
   it is under `/media`, such as `/media/movies`.

The package also puts a **Pley** icon in DSM, which opens Pley.

In [Pley's apps](../apps.md), type the server's address, such as `192.168.1.10`. Add the port
only if you changed it, as in `192.168.1.10:8000`. At home, the apps find the
package by themselves, but not a container.

## Use SSH

A few tasks need a command on the NAS, such as setting a lost password.

1. Turn on SSH in **Control Panel → Terminal & SNMP**.
2. In a terminal on your computer, run `ssh your-name@192.168.1.10`, with the name
   of a DSM administrator and your NAS's address. Type that account's password. A
   command that starts with `sudo` asks for it again.

## Firewall

If DSM's firewall is on, add a rule in **Control Panel → Security → Firewall → Edit
Rules**. For the package, choose **Select from a list of built-in applications** and
tick **Pley**. For Container Manager, allow TCP port 7539. If you give an API
[a port of its own](../integrations.md#give-an-api-its-own-port), add a rule for it:
choose **Custom** and type that TCP port.

The package can cast to Google Cast and AirPlay devices, once you
[turn on casting](../watch/casting-and-remote.md#turn-on-google-cast-and-airplay) in
**Settings → Network**. That needs every UDP port, from your home network only.

DSM can also be the [reverse proxy](../server/reverse-proxy.md) that gives Pley an
HTTPS address.

## Update

- **Package:** download the new package and install it with **Manual Install**.
- **Container Manager:** [over SSH](#use-ssh), run:

  ```sh
  cd /volume1/docker/pley && sudo docker compose pull && sudo docker compose up -d
  ```

Your data stays. [Updating](updating.md) covers the apps, and going back to an older
version.

## Where the data is

In `/var/packages/pley/var` with the package, or `/volume1/docker/pley/config` with
Container Manager. To save a copy, see
[Back up and restore Pley](../server/backups.md).

## Uninstall

- **Package:** choose **Uninstall** in Package Center. DSM asks whether to keep
  Pley's data for a later install (the default) or delete it.
- **Container Manager:** stop and delete the project. To delete your accounts,
  libraries and watch history too, delete the folder `docker/pley`.

Your media files stay.

## If it doesn't work

- **"Pley needs FFmpeg" when you install the package.** Install **FFmpeg 8** or
  **FFmpeg 7** from SynoCommunity, then Pley again.
- **A library stays empty, or Pley can't open a folder.** Give the `pley` user
  **Read only** on the shared folder, as in [Install](#install). In Container
  Manager, check that the user in `PUID` can read it.
- **Settings → Transcoder lists only `libx264` and `libx265`.** Check that the model
  has Intel graphics (Ryzen and Xeon models don't) and that **SynoCli Video Drivers**
  is installed and running. Then uninstall Pley, keeping its data, and install it
  again.
- **4K HDR stutters when Pley converts it.** The graphics of most NAS models are too
  slow to turn 4K HDR into SDR. Play the movie on a TV that shows HDR, choose a lower
  quality, or keep a 1080p version too.

For a lost password, see
[You forgot your password](../troubleshooting/connection.md#you-forgot-your-password).
For anything else, see [Find your problem](../troubleshooting.md).

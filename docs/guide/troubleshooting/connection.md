# Can't connect or sign in

Fix an app that can't find your server, a sign-in that fails through your
domain, and lost passwords, codes and PINs. If someone else runs the server, send
them this page: most fixes are on the server.

## The app doesn't find the server

1. In the app, type the server's address, such as `192.168.1.10`. A router can
   change it: [look it up](../quick-start.md#find-the-servers-address) on the
   server's computer. Add the port if it isn't 7539, as in `192.168.1.10:8000`,
   or if you type `http://` in front.
2. Open `http://192.168.1.10:7539`, with your server's address, in a browser on the
   same device, or on a phone on the same Wi-Fi. If Pley opens there, check the
   address in the app for typing errors.
3. If it doesn't open, check that the device is on your home network, and not on
   a guest Wi-Fi. If you are out, see
   [Watch away from home](../server/remote-access.md).
4. If it opens only on the server's own computer, go to the next section. If it opens
   nowhere, [start Pley](../server/backups.md#stop-start-or-restart-pley).

In Docker, apps can't find the server by themselves unless the container uses
your network directly. The typed address works. See
[Network](../install/docker.md#network).

If the Android app says **Pley isn't allowed on your home network**, allow it in
the app's permissions, in Android's settings.

## Only the server's own computer can open Pley

1. In Pley on that computer, open **Settings → Network** and set **Listen on** to
   **Every network**. The Windows installer picks **Only this computer** unless
   you chose otherwise. In Docker, skip this step.
2. Let TCP port 7539 through the computer's firewall, and UDP port 7539 for apps
   to find the server. Pley's Windows installer does this for private networks: in
   Windows **Settings → Network & internet**, open your connection's properties and
   choose **Private network**. Elsewhere, see [Linux](../install/linux.md#firewall),
   [macOS](../install/macos.md#if-it-doesnt-work) or
   [Synology](../install/synology.md#firewall).
3. In Docker, run `docker ps`. It should show `0.0.0.0:7539->7539/tcp`. With
   `127.0.0.1:7539` in its place, only that computer gets in: take `127.0.0.1:`
   off the port in `compose.yaml`, and run `docker compose up -d`.

## Sign-in fails through your domain

Pley works in a browser, but an app shows one of these:

| Message | Cause | Fix |
|---|---|---|
| **this server calls itself…**, or **it proves itself as…** in the desktop app | The proxy changes the address on the way | See [what the proxy leaves out](../server/reverse-proxy.md#if-it-doesnt-work). If it is only the port, [add the address in Pley](../server/reverse-proxy.md#when-your-address-has-a-port) |
| **this server's address isn't on your network and its connection isn't encrypted** | An `http://` address on the internet | Use an `https://` address, or a VPN. Going ahead anyway adds the server, but signing in then fails. See [Watch away from home](../server/remote-access.md) |
| **Something answers at…, but it isn't Pley.** | The name or port leads to another program | Check the port, and where the proxy sends that name |
| **another device answers there** | The address belongs to another server, or yours was set up again | Forget the server in the app and connect again |

## You forgot your password

Pley has no email to send a new one. Ask an administrator: **Settings → Users**,
your name, **New password**.

If you are the only administrator, set it with a command on the server's computer,
while Pley runs. Put your username in place of `<user>`:

<!-- tabs -->

#### Docker

```sh
docker exec -it pley pley reset-password <user>
```

#### Unraid

In the **Docker** tab, click Pley's icon, choose **Console** and run:

```sh
pley reset-password <user>
```

#### Synology

With the package, sign in to the NAS [over SSH](../install/synology.md#use-ssh)
and run:

```sh
sudo -u pley /var/packages/pley/target/bin/pley --data-dir /var/packages/pley/var reset-password <user>
```

In Container Manager, use Docker's command with `sudo` in front.

#### Linux

```sh
sudo -u pley /usr/local/bin/pley --data-dir /var/lib/pley reset-password <user>
```

If you start Pley by hand, run `./pley reset-password <user>` in its folder.

#### Windows

Right-click the Start button and choose **Terminal (Admin)** or **Windows
PowerShell (Admin)**, then run:

```powershell
& "C:\Program Files\pley-server\pley.exe" --data-dir C:\ProgramData\pley reset-password <user>
```

If Pley runs in the notification area instead of as a service, open PowerShell
normally and leave out `--data-dir C:\ProgramData\pley`.

#### macOS

With PleyServer:

```sh
/Applications/PleyServer.app/Contents/MacOS/pley reset-password <user>
```

With Homebrew:

```sh
pley reset-password <user>
```

<!-- /tabs -->

Type the new password twice, with at least 8 characters. Nothing shows while you
type. The answer must start with `password updated for`. If Pley then says **too
many attempts**, wait 15 minutes or restart it.

If it says `created user`, the username or the data folder was wrong. Pley made a
new account, and your old one is unchanged. Check the spelling, and that the data
folder in the command is [yours](../reference/data-folder.md). Once you're in, delete
the extra account in **Settings → Users**.

The command also turns off that account's two-step sign-in and signs out its
devices and apps. If the server requires two-step sign-in, the person sets it up
again at the next sign-in.

## You lost the phone with your authenticator app

1. When Pley asks for the code, choose **Use a recovery code** and type one of
   those you saved. Each works once.
2. Without a code, ask an administrator: **Settings → Users**, your name,
   **Two-step sign-in → Turn off**.
3. If you are the only administrator, use the command in
   [You forgot your password](#you-forgot-your-password).

## Pley says "too many attempts", or a PIN is locked

After 5 wrong passwords, codes or PINs, you have to wait, 15 minutes at most. The
message says how long. After 100 wrong two-step codes in a row, only a recovery code
signs you in.

A PIN locks for good after 100 wrong tries in a row. Its owner sets a new one in
**Account**, or an administrator does in **Settings → Users**, under **Profile
PIN**.

If Pley says that **an administrator can give it a PIN to switch to it**, that
profile sees more than yours does and has no PIN yet. An administrator sets one in
the same place.

## Pley asks for a setup code

The code protects a server that has no account yet. It is at the end of the link
Pley prints when it starts, such as `/setup?code=ABCD-EFGH`. Each start makes a
new one, so use the last.

| Pley runs on | Where the link is |
|---|---|
| Docker | `docker logs pley` |
| Unraid | Pley's icon → **Logs** |
| Windows | The installer opens it. Later, look in `pley.log` in **Pley Media Server logs** in the Start menu |
| Mac | **Open Pley**, in the menu of the menu bar icon, fills it in. With Homebrew, see [macOS](../install/macos.md#open-pley) |
| Synology, the package | Package Center shows it when Pley starts |
| Synology, Container Manager | The container's **Log** in Container Manager |
| Linux service | `sudo journalctl -u pley` |

If you set Pley up before and it asks again, it started with an empty data
folder. Don't make a new account.
[Stop Pley](../server/backups.md#stop-start-or-restart-pley) and check the folder,
or the volume in Docker.

## The code on the TV isn't accepted

- Codes last 10 minutes. Ask the TV for a new one.
- Codes have no A, E, I, O, U or Y.
- Type it at your server's own address with `/link` at the end, such as
  `http://192.168.1.10:7539/link`.

## An invitation link doesn't work

**This invitation can't be used** means the link was used up, has expired or is
incomplete. Ask for a new one.

If the link starts with a home address such as `http://192.168.1.10:7539`, it only
works in that home. The administrator opens Pley at its public address, and
chooses **Copy link** in **Settings → Invitations** there.

## A Jellyfin app won't sign in

With two-step sign-in on, your password doesn't work in Jellyfin apps. See
[With two-step sign-in](../apps/jellyfin-apps.md#with-two-step-sign-in) for what to
use instead. Without it, see [Jellyfin apps](../apps/jellyfin-apps.md#if-it-doesnt-work).

## "Port is already allocated"

Docker says this when another program uses the port. For 32400 or 8096, that is
usually Plex or Jellyfin. Take those ports out of `compose.yaml`: apps and tools for
Plex and Jellyfin can use Pley's port 7539. For 7539, publish another one, such as
`"8000:7539"`, and add it to the address in the apps, as in `192.168.1.10:8000`.

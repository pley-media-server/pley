# Install Pley on Windows

The installer sets up the Pley server with everything it needs. Pley then runs in
the background, and you open it in a browser. To watch from a server that already
runs, get the [desktop app](../apps/desktop.md) instead.

## What you need

- Windows 11, or 64-bit Windows 10 version 1809 or newer
- An administrator account on the computer
- A computer that stays awake: while it sleeps, nobody can watch

[Requirements](../requirements.md) covers the processor, memory and disk space.

## Install

1. Download `pley-server-<version>-windows-x86_64-setup.exe` from the
   [download page](https://pley.media/download). If Edge holds it back, open the
   **…** beside it and choose **Keep → Show more → Keep anyway**.
2. Open the file. The installer isn't signed, so Windows says **Windows
   protected your PC**. Click **More info**, then **Run anyway**.
3. When Windows asks whether the app may make changes, click **Yes**.
4. Go through Setup. Click **Next** on the pages that aren't listed here:

   | Page | What to choose |
   |---|---|
   | **How Pley runs** | **As a service with an account of its own (recommended)**, which starts with Windows. For media on a NAS, see [below](#let-pley-read-your-media) first. |
   | **Data folder** | Keep `C:\ProgramData\pley`, or pick an empty folder on a larger drive. |
   | **Network** | **Every network, those that come later too**. The page starts on **Only this computer (recommended with a reverse proxy)**, which no phone or TV can connect to. |
   | **Windows Firewall** | Keep what is ticked. For Tailscale or another VPN, choose **Any address, through a VPN such as Tailscale too**. |

5. Click **Install**. On the last page, leave **Open Pley in the browser**
   ticked and click **Finish**.

### Let Pley read your media

As a service, Pley has an account of its own and can't open everything you can.

| Where your media is | What to do |
|---|---|
| Another drive, such as `D:\Movies` | Usually nothing. |
| A NAS or another computer | On **How Pley runs**, choose **As a service, as a user of its own**. On the next page, enter the NAS, such as `\\nas`, and a user name and password that work there. In Pley, type each folder as `\\nas\media\Movies`. Mapped drive letters don't work. |
| Your user folder, such as `C:\Users\<you>\Videos` | After the install, run the command below with your own folder. |

To run it, right-click the Start button and choose **Terminal (Admin)** or
**Windows PowerShell (Admin)**:

```powershell
icacls "C:\Users\<you>\Videos" /grant "NT SERVICE\pley:(OI)(CI)RX"
```

If the folder is already in a library, scan it again afterwards.

The third choice, **In the notification area, as you**, opens everything you can,
but runs only while you are signed in to Windows. To change your choice later, run
Setup again.

## Open Pley

The browser opens on Pley's setup, with the setup code filled in. Create the
administrator account, then add your libraries as in the
[quick start](../quick-start.md#2-create-your-account).

- **On this computer:** open **Pley Media Server** in the Start menu, or go to
  `http://localhost:7539`. A service has no icon in the notification area.
- **On other devices:** go to `http://192.168.1.10:7539`, with this computer's
  IPv4 address in place of `192.168.1.10`. `ipconfig` in a terminal shows it.

In [Pley's apps](../apps.md), type the server's address, such as `192.168.1.10`. Add the port
only if you changed it, as in `192.168.1.10:8000`.

## Graphics card

Install the newest driver from Intel, AMD or NVIDIA and restart Pley. Then
[check that it's used](../server/transcoding.md#check-that-its-used).

## Update

Download the new installer and run it. Setup keeps your data and restarts Pley.
[Updating](updating.md) covers the apps, and going back to an older version.

> [!WARNING]
> Check the **Network** page in Setup. It shows your choices from last time, and they
> replace any change you made since in **Settings → Network**.

## Where the data is

In `C:\ProgramData\pley` for a service, or `%LOCALAPPDATA%\pley` for the
notification area. Both are hidden: paste the path into File Explorer's address
bar. **Pley Media Server logs** in the Start menu opens the logs. To save a copy,
see [Back up and restore Pley](../server/backups.md).

## Run Pley without installing it

Download `pley-server-<version>-windows-x86_64.zip` from
[Pley's releases](https://github.com/pley-media-server/pley/releases), extract it
and run `pley.exe`. Pley runs as you, in the notification area, and keeps its
data in `%LOCALAPPDATA%\pley`.

## Uninstall

1. Open Windows **Settings → Apps → Installed apps** (**Apps & features** on
   Windows 10) and uninstall **Pley Media Server**.
2. At **Delete Pley's data too?**, choose **No** to keep your accounts, libraries
   and watch history for a later install.

If the folder also holds recordings or subtitles you added, the uninstaller
leaves it: delete it yourself. Your media files stay.

## If it doesn't work

- **There is no Run anyway.** Smart App Control is blocking the installer, and
  takes no exception for one app. The only way is to turn it off in **Windows
  Security → App & browser control**, which lowers protection for every program.
- **Phones and TVs can't connect.** In Pley, set **Settings → Network → Listen
  on** to **Every network**. In Windows **Settings → Network & internet**, open
  your connection's properties and choose **Private network**.
- **Port 7539 is taken.** Stop the program that Setup names, or change **Port** on
  the **Network** page and type the address with that port in the apps.
- **A library stays empty.** Pley can't read the folder. See
  [Let Pley read your media](#let-pley-read-your-media).
- **The last page says "None of them uses a GPU".** Install your graphics card's
  driver. If that isn't enough, run Setup again and turn off **Let the service
  write only in its data folder (recommended)**.

For a lost password, see
[You forgot your password](../troubleshooting/connection.md#you-forgot-your-password).
For anything else, see [Find your problem](../troubleshooting.md).

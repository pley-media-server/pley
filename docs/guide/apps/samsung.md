# Pley on a Samsung TV

Install Pley on a Samsung TV from 2018 or newer and sign in with a code.
Samsung's app store doesn't have Pley, so you send it to the TV from a computer.

## What you need

- A Windows, Mac or Linux computer on the same network as the TV.
- A free Samsung account, for the certificate your TV asks for.
- One of Pley's two Samsung apps, from the
  [download page](https://pley.media/download). If you aren't sure which, take
  **Pley**.

| | Pley | Pley (native) |
|---|---|---|
| TVs | All from 2018 (Tizen 4.0 or newer) | From 2025, and older ones updated to Tizen 9 |
| File | `pley-samsung-web-….wgt` | `pley-samsung-native-….tpk` |
| Plays videos from a USB drive | No | Yes |
| **Find subtitles…** in the player | Yes | No |
| Works with Voice Guide | Yes | No |

## Install

### Turn on developer mode

1. Find your computer's address on your network, such as `192.168.1.10`. On
   Windows, run `ipconfig` in Command Prompt and read **IPv4 Address**. On a Mac,
   open **System Settings → Wi-Fi → Details**.
2. On the TV, open **Apps**. If there is an **App Settings** button at the
   bottom, open it.
3. Press `12345` on the remote. If it has no number buttons, its **123** button
   shows them on the screen. A developer mode window opens.
4. Set **Developer mode** to **On**, type your computer's address and choose
   **OK**.
5. Hold the remote's power button until the TV restarts and shows its logo.
   Standby isn't enough. **Develop Mode** then shows at the top of **Apps**.

### Put Pley on the TV

Apps2Samsung is a free program, made by neither Pley nor Samsung. Samsung's own
tools take longer and need a terminal.

<!-- tabs -->

#### Apps2Samsung

1. Install [Apps2Samsung](https://github.com/Apps2Samsung/Apps2Samsung/releases)
   on the computer whose address you typed on the TV, and open it.
2. Pick your TV. If the TV isn't ready, the program says what is missing.
3. On the **Install** tab, choose **Install a file…** and pick Pley's package.
4. The first time, sign in to your Samsung account in the browser window that
   opens. Apps2Samsung keeps the certificate for later.
5. Open **Pley** from the TV's apps.

Windows 11 doesn't start Apps2Samsung while Smart App Control is on. Use
Samsung's tools there.

#### Samsung's tools

1. Install the [Tizen SDK](https://download.tizen.org/sdk/Installer/tizen-sdk_10.0/)
   from the file that starts with `web-ide` and names your system. In its
   **Package Manager**, on the **Extension SDK** tab, add **Samsung Certificate
   Extension**.
2. Put Pley's package in your Downloads folder and rename it `pley.wgt`. If your
   computer hides the `.wgt` ending, type only `pley`.
3. Open a terminal and let it find the SDK's commands. If the SDK is in another
   folder than `tizen-studio`, change that part. In Command Prompt on Windows:

   ```bat
   set "PATH=C:\tizen-studio\tools;C:\tizen-studio\tools\ide\bin;%PATH%"
   ```

   On macOS or Linux:

   ```sh
   export PATH="$HOME/tizen-studio/tools:$HOME/tizen-studio/tools/ide/bin:$PATH"
   ```

4. Connect to the TV, with its address in place of `192.168.1.30`:

   ```sh
   cd Downloads
   sdb connect 192.168.1.30
   sdb devices
   ```

   The TV's line ends with its name, such as `QN55S90C`.
5. In the SDK's **Certificate Manager**, make a **Samsung** profile for **TV**
   named `pley`, as in
   [Samsung's instructions](https://developer.samsung.com/smarttv/develop/getting-started/setting-up-sdk/creating-certificates.html).
   Give the distributor certificate the privilege **Public** and add your TV to
   it. Keep the author certificate's file and password: updates need the same one.
6. Back in the terminal, install Pley, with your TV's name in place of
   `QN55S90C`:

   ```sh
   tizen install-permit -t QN55S90C
   tizen package -t wgt -s pley -- pley.wgt
   tizen install -n pley.wgt -t QN55S90C -- .
   ```

7. Open **Pley** from the TV's apps.

For **Pley (native)**, name the package `pley.tpk` and write `tpk` for `wgt` in
each command.

<!-- /tabs -->

### Update Pley

The TV doesn't update Pley by itself. Install the newer package over the old one,
with the same certificate. With Samsung's tools, that is steps 2 to 4 and the
last two commands of step 6.

## Sign in

1. Open Pley and pick your server. If it isn't listed, choose **Enter an
   address**, type it, such as `192.168.1.10` or `https://media.example.com`, and
   choose **Connect**. Add the port only if it isn't 7539, as in
   `192.168.1.10:8000`.
2. Scan the QR code with your phone, or open the address the TV shows in a browser
   and type the code.
3. Sign in there if it asks. Check that the code is the one on your TV, then
   choose **Continue** and **Allow**. The TV then shows Home.

![Pley's Home on a Samsung TV: the menu on the left, a new movie with a Play button, and Continue Watching](../../images/guide/samsung-home.webp)

To use another server later, choose **Settings → Server → Switch server**. To sign
out, choose **Settings → Sign out**.

## Use the remote

While a video plays:

| Button | Pley | Pley (native) |
|---|---|---|
| OK | Pauses or plays | Shows the controls |
| Left, Right | 10 seconds back or forward, faster when held | The same, once you press OK or wait 5 seconds |
| ◀◀, ▶▶ | 30 seconds back or forward | 30 seconds back or forward |

In Live TV, Up, Down and the channel buttons change channel, and the number
buttons go to one. On other pages, hold OK on a title to mark it as watched, add
it to a list and more.

More: [Playback and quality](../watch/playback.md) and
[Subtitles and audio](../watch/subtitles-and-audio.md).

## Formats and limits

- These TVs have no Dolby Vision and no DTS sound. Pley plays the movie's HDR10
  picture where it has one, and converts the rest.
- Neither app has playback speed, audiobooks or downloads. See
  [Compare the apps](../apps.md).

## If it doesn't work

- **The computer can't connect to the TV.** If your computer's address changed,
  type the new one in the TV's developer mode window and restart the TV.
- **The TV refuses the package.** With Samsung's tools, make a distributor
  certificate that lists this TV, then run step 6 again.
- **The TV refuses an update.** The Pley on it has another certificate. Delete it
  from the TV, then install the new package.
- **Converted videos have no sound on a 2019 TV.** Turn off **Settings → Audio →
  Surround sound in converted videos**.
- **A skip or resume jumps back on a TV from before 2020.** See
  [Playback problems](../troubleshooting/playback.md#samsung-tvs-from-before-2020-jump-back-after-a-skip).
- **The TV doesn't find your server, or the sign-in fails.** See
  [Connecting and signing in](../troubleshooting/connection.md).

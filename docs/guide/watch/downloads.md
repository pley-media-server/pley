# Download movies and episodes to watch offline

Save videos on an Android phone or tablet, or on a computer, and watch them
without a connection. The apps for TVs, Roku and Kodi don't download.

| | Android app | Desktop app | Web browser |
|---|---|---|---|
| What you can save | Movies, episodes, whole seasons | Movies, episodes | Movies, episodes |
| Quality | Original or smaller | Original | Original |
| Plays in | Pley | Your video player | Your video player |
| Keeps your place | Yes | No | No |

Music, audiobooks and Live TV recordings can't be downloaded.

Anyone who may watch a title can download it. Administrators can't turn that off.

## Download on an Android phone or tablet

1. Open the movie or the show.
2. Tap **Download** on a movie, or the download button beside an episode. For a
   whole season, tap the download button at the top of its list.
3. Follow it under **Me → Downloads**, and tap it there to play it.

![Two screens of the Android phone app: a season with its download buttons, and Downloads with a movie on its way and episodes that are ready](../../images/guide/phones-downloads.webp)

Pley downloads one video at a time, with its text subtitles. Your place and
what you've watched go to the server when the phone reaches it again, and the
next downloaded episode follows by itself.

### Use less space, or mobile data

Both are in **Me → Settings → Downloads**.

| Setting | Default | What it does |
|---|---|---|
| **Quality** | Original | Keeps the original file when the phone can play it. At a lower quality the server converts the file first, which takes a while |
| **Download on mobile data** | Off | When off, downloads wait for Wi-Fi |

When a title has several versions, Pley takes the highest resolution your phone
plays, up to 1080p. A download starts only if 500 MB would stay free after it.

### Delete downloads

In **Me → Downloads**, choose **Delete download** on one. **Me → Settings →
Downloads → Delete all downloads** removes every one on the device, for all
servers and profiles. Uninstalling Pley deletes them too. Other apps can't open
these files.

## Download with the desktop app

1. Open the title's page. If it has several versions, choose one.
2. Choose **More actions → Download**. The menu shows the size.
3. Follow the progress in the bar at the top.
4. To watch it later, open the account menu, then **Servers and downloads**,
   and choose **Play in your video player**. That page opens without the server.

The files are in the `pley` folder in your `Videos` folder (`Movies` on a Mac),
or in `Downloads` if you have none. An interrupted download continues by itself
when the server is back, or when you open the app again.

Pley doesn't mark the title as watched when you finish it in your own player. Use
the button on the title's page.

On a Mac, the server makes an MP4 first when QuickTime can't play the original.
If video transcoding is off on the server, you get the original and need another
player, such as VLC.

## Download in a browser

Open the title's page and choose **More actions → Download**. The browser saves
the original file with its other downloads, named after the title. Play it in
any video player that supports its format.

## If it doesn't work

- **"Waiting for Wi-Fi".** Connect to Wi-Fi, or turn on **Download on mobile
  data**.
- **"Waiting for your server".** The phone can't reach the server. Check your
  connection, and see
  [Connecting and signing in](../troubleshooting/connection.md).
- **"Preparing on the server" takes long.** The server is converting the video.
  For the fastest download, set **Quality** to **Original**.
- **"Didn't download".** The reason is beside it in **Me → Downloads**. Fix it,
  then tap **Try again**. If the server can't make smaller downloads, set
  **Quality** to **Original**.
- **Downloads stop in the background.** Android 15 and newer limit how long an
  app may download in a day. Open Pley to continue.

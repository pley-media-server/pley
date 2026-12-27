# Use Jellyfin apps with Pley

Watch from your Pley server in an app made for Jellyfin, on a device that has no
Pley app, such as an iPhone, an iPad or an Apple TV. You add the server by its
address and sign in with your Pley username and password.

If [one of Pley's own apps](../apps.md) runs on your device, use that: Jellyfin
apps can't show everything Pley has.

## What you need

- A Pley account with a password. A profile without one can't sign in to these
  apps.
- Your username. Pley's web app shows it after an `@` in **Account → Profile and
  Security**.
- The server's address, such as `http://192.168.1.10:7539` or
  `https://media.example.com`. These apps can't find a Pley server by themselves.
- **Settings → Network → Jellyfin-compatible API** turned on by an administrator.
  It is on by default.

## Choose an app

Get the app from its own store or website.

| App | Device | With Pley |
|---|---|---|
| Jellyfin for Android TV | Android TV | Tested |
| Findroid | Android | Tested |
| JellyCon | Kodi 21 | Tested |
| Plezy | Windows | Tested |
| Infuse | Apple devices | Not fully tested |
| Streamyfin | iPhone, iPad, Android | Not fully tested |
| Moonfin | Roku | Not fully tested |

Tested covers signing in, browsing, playing, resuming and watched marks. Other
Jellyfin apps, such as Swiftfin and Finamp, aren't tested.

## Sign in

1. In the app, add a Jellyfin server.
2. Type your Pley server's address.
3. Sign in with your Pley username and password.

To sign the app out later, open **Account → Profile and Security → Tokens for
other apps** in Pley's web app and choose **Revoke** beside its name. A new
password, or 90 days without using the app, signs it out too.

### With two-step sign-in

An account with two-step sign-in can't sign in this way, because the app has
nowhere to type the code. If the server requires two-step sign-in, no account can.
An app that takes an API key or a token can use one from Pley:

1. In Pley's web app, open **Account → Profile and Security → Tokens for other
   apps** and choose **New token**.
2. Type the app's name, and leave **Watch** as the only thing it may do.
3. If you use the app only at home, tick **This computer and home network**.
4. Choose **Make token** and copy the token. Pley shows it once.
5. Paste it where the app asks for an API key.

If the app asks only for a password, use Pley's web app or one of its own apps.

## What works

These work in Jellyfin apps that have them:

- movies, shows, music, collections, playlists and search
- playing files as they are, or converted by the server
- subtitles, chapters, and skipping intros and credits
- your audio and subtitle languages, which are the same in every app: change them in
  Pley or in the Jellyfin app
- resume points, watched marks and favorites, shared with Pley's own apps (a
  favorite movie or show is on My List)
- downloads of the original file

These don't work in any Jellyfin app:

- Live TV and audiobooks
- Quick Connect, Jellyfin's sign-in with a code
- SyncPlay, lyrics, instant mixes and theme songs
- managing the server, which you do in Pley's web app

For tools such as Tracearr, Radarr and Sonarr, see
[Connect other tools](../integrations.md).

## If it doesn't work

- **The app finds no server at the address.** Type `http://` or `https://` in
  front, and at home the port, usually 7539. Then open the same address in a
  browser on that device to check that Pley answers.
- **The name or password is refused.** Try them in Pley's web app. If it asks for
  a code there, see [With two-step sign-in](#with-two-step-sign-in).
- **A video plays in Pley and fails in the app.** Update your server and the app.
  If it still fails, choose a lower quality in the app, and see
  [Playback problems](../troubleshooting/playback.md).

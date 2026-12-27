# Find your problem

Find what you see in the lists below. Each row leads to the fix. If yours isn't
there, [ask for help](#ask-for-help).

## Look here first

**If you run the server**, open **Settings → Troubleshooting** in the web app or
the desktop app:

- **Health** lists what is wrong with the server, often with a link to the
  setting that fixes it. **Check again** also looks into the library folders.
- **Recent plays** says why a video was converted, was too slow or didn't start.

**If you only watch**, open **Playback details** in the player. It says how the
video plays and why. [Playback and quality](watch/playback.md#see-how-a-video-plays)
says where each app has it. For the rest, ask the person who runs the server.

## Installing and updating

If Pley doesn't install or start, see the end of the page for your system:
[Docker](install/docker.md#if-it-doesnt-work),
[Unraid](install/unraid.md#if-it-doesnt-work),
[Synology](install/synology.md#if-it-doesnt-work),
[Windows](install/windows.md#if-it-doesnt-work),
[macOS](install/macos.md#if-it-doesnt-work) or
[Linux](install/linux.md#if-it-doesnt-work). The
[log](server/monitoring.md#read-the-log) often says why.

If an app doesn't install, or is gone from your TV, see the end of its page:
[Android TV](apps/android-tv.md#if-it-doesnt-work),
[Samsung](apps/samsung.md#if-it-doesnt-work),
[LG](apps/lg.md#if-it-doesnt-work),
[Roku](apps/roku.md#if-it-doesnt-work),
[Kodi](apps/kodi.md#if-it-doesnt-work) or the
[desktop app](apps/desktop.md#if-it-doesnt-work). Apps don't update themselves: see
[Updating](install/updating.md#update-the-apps).

## Playback

| What you see | Fix |
|---|---|
| Playback details says Transcoding | [It says Transcoding instead of Direct play](troubleshooting/playback.md#it-says-transcoding-instead-of-direct-play) |
| Video stutters, stops to load or buffers | [Video stutters](troubleshooting/playback.md#video-stutters-or-keeps-buffering) |
| High processor use, or the graphics card isn't used | [Transcoding is slow](troubleshooting/playback.md#transcoding-uses-the-processor-or-is-too-slow) |
| "Maximum of 4 transcodes", or another message instead of the video | [A video doesn't start](troubleshooting/playback.md#a-video-doesnt-start) |
| Washed out, green or purple picture | [Colors look wrong](troubleshooting/playback.md#colors-look-washed-out-green-or-purple) |
| A black screen for a second or two at the start | [The screen goes black](troubleshooting/playback.md#the-screen-goes-black-when-a-video-starts) |
| No sound | [No sound](troubleshooting/playback.md#no-sound) |
| No subtitles, or only **Find subtitles…** | [Subtitles are missing](troubleshooting/playback.md#subtitles-are-missing) |
| **Skip Credits** or **Up next** too early | [Skip Credits](troubleshooting/playback.md#skip-credits-comes-before-the-end) |
| A skip jumps back on an older Samsung TV | [Samsung TVs](troubleshooting/playback.md#samsung-tvs-from-before-2020-jump-back-after-a-skip) |

## Libraries

| What you see | Fix |
|---|---|
| Nothing in the library | [The library is empty](troubleshooting/library.md#the-library-is-empty) |
| A new file isn't listed | [New files don't show up](troubleshooting/library.md#new-files-dont-show-up) |
| No posters or summaries | [Movies have no posters](troubleshooting/library.md#movies-have-no-posters-or-summaries) |
| The wrong title, poster or year | [Wrong match](troubleshooting/library.md#a-movie-or-show-is-matched-to-the-wrong-title) |
| The same movie twice | [One movie shows twice](troubleshooting/library.md#one-movie-shows-twice-or-two-movies-became-one) |
| An NFO file you changed does nothing | [NFO files](troubleshooting/library.md#changes-to-an-nfo-file-dont-show) |
| Deleted files are still there | [Deleted files](troubleshooting/library.md#deleted-files-still-show) |
| Others see a title and you don't | [Missing for one person](troubleshooting/library.md#a-title-is-missing-for-one-person) |

## Connecting and signing in

| What you see | Fix |
|---|---|
| "Can't reach your server", or no server is found | [The app doesn't find the server](troubleshooting/connection.md#the-app-doesnt-find-the-server) |
| Phones and TVs can't open Pley | [Only the server's computer can](troubleshooting/connection.md#only-the-servers-own-computer-can-open-pley) |
| "This server calls itself…", "isn't encrypted" | [Sign-in through your domain](troubleshooting/connection.md#sign-in-fails-through-your-domain) |
| Forgotten password | [You forgot your password](troubleshooting/connection.md#you-forgot-your-password) |
| Lost authenticator app | [You lost the phone](troubleshooting/connection.md#you-lost-the-phone-with-your-authenticator-app) |
| "Too many attempts", or a locked PIN | [Too many attempts](troubleshooting/connection.md#pley-says-too-many-attempts-or-a-pin-is-locked) |
| Pley asks for a setup code | [Setup code](troubleshooting/connection.md#pley-asks-for-a-setup-code) |
| The TV's code is refused | [The code on the TV](troubleshooting/connection.md#the-code-on-the-tv-isnt-accepted) |
| An invitation doesn't open | [Invitations](troubleshooting/connection.md#an-invitation-link-doesnt-work) |
| A Jellyfin app refuses your password | [Jellyfin apps](troubleshooting/connection.md#a-jellyfin-app-wont-sign-in) |
| "Port is already allocated" in Docker | [The port is taken](troubleshooting/connection.md#port-is-already-allocated) |

## Live TV

| What you see | Fix |
|---|---|
| A channel doesn't play | [A channel doesn't start](troubleshooting/live-tv.md#a-channel-doesnt-start) |
| "All connections are in use" | [Connections](troubleshooting/live-tv.md#all-connections-are-in-use) |
| No programs in the guide | [Channels have no programs](troubleshooting/live-tv.md#channels-have-no-programs) |
| Programs some hours off | [Wrong time](troubleshooting/live-tv.md#programs-show-at-the-wrong-time) |
| A channel isn't there | [A channel is missing](troubleshooting/live-tv.md#a-channel-is-missing) |
| All of Live TV isn't there | [Live TV isn't there for someone](troubleshooting/live-tv.md#live-tv-isnt-there-for-someone) |
| Stutter, or jagged lines | [A channel stutters](troubleshooting/live-tv.md#a-channel-stutters-or-shows-jagged-lines) |
| An HDHomeRun with no channels | [HDHomeRun](troubleshooting/live-tv.md#an-hdhomerun-isnt-found-or-has-no-channels) |
| A failed recording | [A recording failed](troubleshooting/live-tv.md#a-recording-failed) |

## Other problems

| What you see | Fix |
|---|---|
| Your TV isn't in **Play on…** | [Casting and remote control](watch/casting-and-remote.md#if-it-doesnt-work) |
| A download stops or doesn't play | [Downloads](watch/downloads.md#if-it-doesnt-work) |
| A request can't be sent, or is never ready | [Requests](watch/requests.md#if-it-doesnt-work) |
| Subtitles are early or late | [Fix the timing](watch/subtitles-and-audio.md#fix-subtitles-that-are-early-or-late) |
| Sound and picture are out of sync | [Fix the sound](watch/subtitles-and-audio.md#fix-audio-that-is-out-of-sync) |
| A tool's token is refused | [Connect other tools](integrations.md#if-it-doesnt-work) |
| Error 502 or 504 at your domain | [Reverse proxies and HTTPS](server/reverse-proxy.md#if-it-doesnt-work) |
| Pley fills the disk | [Free some space](reference/data-folder.md#free-some-space) |
| Pley doesn't start after an update | [Updating](install/updating.md#if-it-doesnt-work) |
| The database is damaged | [Back up and restore](server/backups.md#if-it-doesnt-work) |

## Ask for help

A report tells others what they need to know about your server. Only an
administrator can make one.

1. In **Settings → Troubleshooting**, turn on **Debug log**. It turns itself off
   after 30 minutes.
2. Do what went wrong again.
3. Choose **Create report**. Under **What happened?**, write what you did, what
   you expected and what you saw.
4. Turn on **Include the log's warnings and errors**.
5. Read the report. Pley leaves out the keys, addresses and account names it
   knows, but titles and folder names may remain.
6. Choose **Copy**, and paste it where you ask.

| What you have | Where to go |
|---|---|
| Something is broken | [GitHub issues](https://github.com/pley-media-server/pley/issues). Search first: someone may have the answer |
| A question or an idea | [Pley's Discord](https://discord.gg/wSsVdRRnT3) |
| A wrong translation | [Correct it](develop/contributing.md#correct-a-translation) |
| A security problem | [Report it privately](server/security.md#report-a-security-problem) |

> [!WARNING]
> Don't post the whole log in public. It names people, titles and addresses.

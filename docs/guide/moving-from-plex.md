# Moving from Plex to Pley

Pley reads your Plex server and brings over your libraries, the people in your
Plex Home, what everyone watched, and your collections, playlists and edits. It
changes nothing on Plex, and both servers can run side by side on the same
files. Only an administrator can do it, in Pley's web app.

## What comes over

| In Plex | In Pley |
|---|---|
| Movie, TV show and music libraries | A new library, or the one that already has the files |
| Your own account | Your Pley account |
| The people in your Plex Home | A profile each, without a password, with their libraries, age limit, label rules and picture |
| Watched titles, resume points, ratings and plays | The same, for each person |
| Collections of movies and TV shows | The same, in their order. Smart ones when Pley can follow their rules |
| Playlists | The same, for each person |
| Matches, edited fields and labels | The same |
| Dates added | The earlier of Plex's and Pley's |
| Rows on Home and Recommended | The same rows, in the same order |

These stay behind:

- posters and backgrounds, which Pley fetches itself,
- smart playlists, and collections of music,
- passwords,
- your Plex Watchlist: add its titles to [My List](watch/lists.md) again,
- Live TV and DVR: [set up your channels](live-tv.md) in Pley,
- people you share with outside your Plex Home. [Invite
  them](server/people.md#invite-a-friend) to Pley instead.

## What Pley doesn't have

Check that you can do without these:

- photo libraries,
- watching together from different homes,
- emails, newsletters and webhooks,
- theme songs, and clips before a movie,
- a sleep timer,
- a relay: to watch away from home, you need
  [a VPN, a reverse proxy or a tunnel](server/remote-access.md).

[Compare the apps](apps.md) shows what each app can do.

## Before you start

- [Install Pley](quick-start.md) where it can read the media files that Plex
  uses. In a container, mount the same folders.
- Keep Plex running until the import is over.
- You don't have to rename your files. Pley reads the names that Plex does, with
  `{edition-…}` and `{tmdb-…}`. Only a movie split into `cd1` and `cd2` differs: it
  shows as two versions. See [Naming movies and shows](libraries/naming.md).
- [Get a free TMDB key](libraries/metadata.md#add-a-tmdb-api-key). Pley needs it
  to keep Plex's matches. Add it on **Your server** during setup, or in
  **Settings → Metadata → TMDB API key**.
- Have the sign-in of the Plex account that owns the server at hand, and the
  PINs of the people in your Plex Home.

## Import from Plex

1. On a new server, choose **Bring over my Plex server** when setup asks how
   you would like to start. On a server already in use, open **Settings →
   Libraries** and choose **Import from Plex**.
2. Choose **Sign in with Plex** and allow Pley in the window that opens. If that
   doesn't work, choose **Use a Plex token instead** and paste a token of the
   account that owns the server.
3. If you have several servers, choose one under **Which server?**. If Pley can't
   reach it, type its address under **Or its address**, such as
   `http://192.168.1.10:32400`.
4. Turn off the libraries you don't want. For each of Plex's folders, check where
   Pley sees it: the right folder says **Plex's files are here**. If Pley can't
   find a library's folders, the library starts turned off. Choose the folder that
   holds the same files, and it turns on.

   ![The libraries of a Plex server in Pley's import, each with a switch and the folder where Pley finds its files](../images/guide/plex-libraries.webp)

5. Under **Who comes over**, turn off anyone you don't want. Type a person's
   **Plex PIN** to give their profile the same one. Without the right PIN, Plex
   may refuse, and that person is left out.

   ![The people of a Plex Home in Pley's import, each with a switch and a field for their Plex PIN](../images/guide/plex-people.webp)

6. Under **What to bring**, turn off what you'd rather start over: **Watch
   history**, **Collections and playlists** or **Matches and edits**.
7. Choose **Start the import**.

The import can take a while on a big server, and continues when you close the page.
You can start watching once everyone's watch history is there. Posters and
details follow.

If you choose **Stop the import**, or Pley restarts, what came over stays.
**Import again** brings the rest, and starts with signing in to Plex.

**See what came over**, in **Settings → Libraries**, opens the report. It counts
what came for each library and person, and names some of the titles Pley didn't
find.

## After the import

- **Passwords:** give one to anyone with a device of their own, in **Settings →
  Users**. Without one, a profile opens only from **Who's watching?** on a device
  you signed in.
- **Age limits:** Plex's Little kid, Older kid and Teen become 5, 11 and 14
  years. Where Pley can't keep one of Plex's rules, it hides more, and the report
  says so. See [Kids and age limits](server/age-limits.md).
- **Apps:** install Pley on each TV and phone, as Plex's own apps can't connect
  to it. [Compare the apps](apps.md) lists them.
- **Tools:** [Kometa](integrations/kometa.md) and
  [Tautulli](integrations/tautulli.md) work with Pley. Overseerr, Jellyseerr and
  Seerr don't: Pley takes [requests](watch/requests.md) itself. People who came from
  Plex can't ask until you [allow them](watch/requests.md#choose-who-may-ask).

## Use both for a while

Pley uses port 7539 and Plex 32400, so both can run. What you watch in one
doesn't show in the other. To catch up, import again: that brings what is new in
Plex and removes nothing from Pley. To sync watched titles all the time, use
[CrossWatch](integrations/crosswatch.md).

## If it doesn't work

| What you see | What to do |
|---|---|
| **This Plex account doesn't own a Plex server**, or its servers belong to someone else | Sign in with the account that owns yours. If Plex signs you straight in, switch accounts on Plex's page first. |
| **None of Plex's files are here** | Choose the folder above or below. It has to hold the same files Plex sees. |
| **Pley can't open this folder** | The user Pley runs as can't read it, or it isn't mounted in the container. See [Missing or wrong titles](troubleshooting/library.md#the-library-is-empty). |
| **Not brought: Plex asked for their PIN**, or **Plex didn't let Pley in as them** | Import again and type that person's PIN. |
| A library **stays closed to this profile** | It holds more than Plex shared with them. Open it for them in **Settings → Users**. |
| A profile with labels it never sees doesn't see a library | The library still waits for Plex's labels. Import it again, or choose **Show it now** in **Settings → Libraries**. |
| The report lists titles it didn't find | Pley finds a title by its file or its TMDB, IMDb or TVDB id, never by name alone. Music is found by its file only. Check that the file is in the library, then import again. |

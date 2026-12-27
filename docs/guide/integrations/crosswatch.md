# Sync Pley with Trakt and SIMKL using CrossWatch

CrossWatch copies watch history, progress and My List between Pley and services
such as Trakt and SIMKL, or another media server. It has no entry for Pley: you
add Pley as a Jellyfin server, with a Pley username and password.

> [!WARNING]
> What CrossWatch marks as watched in Pley gets the date of the sync, not the
> date you watched it. Send from Pley to the other service first, which keeps
> the dates.

## What syncs

| What | From Pley | To Pley |
|---|---|---|
| Watch history | Yes, with its dates | Yes, dated on the day of the sync |
| Progress in a title | Yes | Yes |
| My List (Watchlist in CrossWatch) | Yes | Yes, movies and shows |
| Ratings | No | No |
| Second and later plays of a title | No | No |

- CrossWatch needs a title's ids, so it skips titles that Pley [hasn't
  matched](../libraries/metadata.md).
- A connection syncs one person, the one who signs in. For someone else, click
  **New instance** in the connection and sign in with their Pley account.

## Connect Pley

CrossWatch's web page is on port 8787.

1. In CrossWatch, open **Settings → Connections**, click **Add media server**
   and choose **Jellyfin**.
2. In **Server URL**, type Pley's address, such as `http://192.168.1.10:7539`.
   In Docker, `localhost` is CrossWatch's own container, so use the server's
   address.
3. Choose **Username and Password**. **Quick Connect**, which CrossWatch
   recommends, doesn't work with Pley.
4. Type the username and password of the Pley account, and click **Sign in with
   password**.
5. Click **Save changes**.

To leave some libraries out, open **Whitelisting**, click **Load libraries** and
choose the ones to sync.

Then connect Trakt, SIMKL or the other service as CrossWatch asks.

## Sync the first time

1. In **Settings → Sync pairs**, choose Pley's connection (Jellyfin) as the
   source and the other service as the target.
2. Choose **One-way**.
3. For **History**, turn on **Enable** and **Add**. Do the same for **Progress**
   and **Watchlist** if you want them, and leave Watchlist's mode on
   **Favorites**.
4. Leave **Remove** off for now. With it on, what you take away at the source
   also goes from the target.
5. Under **General**, turn on **Dry run**, which applies to every pair, and click
   **Save**.
6. On the **Main** tab, click **Synchronize** and look at what it would change.
7. Turn **Dry run** off again, save, and click **Synchronize**.

Repeat it on a schedule in **Settings → Scheduling**. To bring history into Pley
as well, choose **Two-way** once the first sync has gone well.

> [!NOTE]
> Pley takes a movie off My List once it's watched. With **Remove** on for the
> Watchlist, CrossWatch takes it off the other service's list too.

## Scrobble while you watch

A sync runs from time to time. CrossWatch's Watcher sends what plays within
about half a minute, but it needs a token that only a Pley administrator can
make, and CrossWatch's command line to enter it.

1. In Pley, sign in as the administrator that CrossWatch is connected with and
   [make a token](../integrations.md#make-a-token) with **See everyone's
   activity**.
2. Give it to CrossWatch, here in a container named `crosswatch`:

   ```sh
   docker exec -it crosswatch cw auth token create --local
   docker exec -it crosswatch cw config set jellyfin.access_token YOUR_TOKEN
   ```

   The first command lets `cw` in and is needed only once.
3. In CrossWatch, open **Settings → Scrobbler** and click **Add watcher**.
   Choose Jellyfin as the **Source** and your service as the **Destination**.
4. Type your Pley username in **Username whitelist**. Without it, what everyone
   on the server plays goes to your account.
5. Click **Save changes**, then **Start**. Turn on **Autostart** to keep it
   running.

The token replaces the password sign-in for syncing too. If you sign in again on
CrossWatch's page, the Watcher sees nothing until you enter the token again.

## If it doesn't work

- **The sign-in is refused.** An account without a password can't sign in. One
  with two-step sign-in needs a token. With the commands
  [above](#scrobble-while-you-watch), enter Pley's address as `jellyfin.server`
  and the token as `jellyfin.access_token`. Then click **Auto-Fetch** on the
  connection's **Settings** tab.
- **It worked and then stopped.** Sign in again. The sign-in ends when the
  account's password changes, after 90 days unused, or when someone revokes it
  in Pley under **Account → Profile and Security → Tokens for other apps**.
- **The Plex connection doesn't work.** It signs in at plex.tv. Use the Jellyfin
  one.

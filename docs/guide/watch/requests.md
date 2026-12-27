# Request movies and shows

Ask for a movie or a show your server doesn't have, and follow it until it's
ready to watch. An administrator turns requests on and approves them. With
Radarr and Sonarr connected, approving one also starts the download.

## Ask for a title

1. Open **Discover** in the menu (in **Me** on an Android phone), or search for
   the title.
2. Open it and choose **Request**.
3. For a show, tick the seasons you want, then confirm.

If **Discover** isn't in the menu, requests are off or your account may not ask.

A label on each poster says **In library**, **Partly in library**,
**Requested** or **Declined**. For a show you have some seasons of, choose
**Request more seasons**. If someone asked for the title before you, choose
**Tell me too** to hear when it's ready. **Stop following** ends those notices.

![Discover, with rows of posters labeled In library and Requested](../../images/guide/discover.webp)

## Follow your requests

**Your requests**, beside **Discover**, shows how each one is going: waiting for
approval, downloading, or ready to watch. The web, desktop and Android phone apps
tell you when a request is approved, declined or ready, and TV apps when it's
ready. Pley doesn't send email or notify a phone while the app is closed.

**Withdraw** takes back a request that waits for approval or couldn't be sent. If
one was declined, you can ask again after 30 days.

## Turn on requests

For administrators, in the web or desktop app.

1. Add a free [TMDB API key](../libraries/metadata.md#add-a-tmdb-api-key) if the
   server has none. Discover needs it.
2. Open **Settings → Requests** and turn on **Take requests**.
3. To limit how much each person asks for, set **Movies per 7 days** and
   **Seasons per 7 days**. `0` means no limit. Administrators have none.
4. To have approved titles downloaded, connect
   [Radarr and Sonarr](../integrations/radarr-sonarr.md#send-approved-requests).

**Discover** and **Your requests** show in the menu of everyone who may ask.
For administrators, **Requests** replaces **Your requests** and lists everyone's.

## Choose who may ask

In **Settings → Users**, open an account, then its **Access** tab. Under
**Requests**, choose one:

| Choice | What happens |
|---|---|
| **May ask, for an administrator to approve** | Each request waits for you. This is the default |
| **May ask, approved as asked** | Requests go straight through |
| **May not ask** | No Discover, no requests |

Profiles without a password, accounts with an age limit and people brought over
from Plex start at **May not ask**. If you allow an account with an age limit, it
sees only titles within that limit.

## Approve or decline

1. Open **Requests** in the menu. **Needs attention** lists what waits for you.
2. Choose **Approve** to send it as it is. To change the quality profile, the
   folder or the seasons first, open the **…** menu beside it and choose
   **Approve…** (web, desktop and Android phone apps).

   ![The window that approves a request, with a quality profile and a folder to choose](../../images/guide/approve.webp)

3. To refuse, choose **Decline**. If you add a reason, the person sees it.

To decide on several at once, tick them.

Movies go to Radarr and shows to Sonarr. Without them, an approved request waits
until you add the title yourself. Either way it becomes ready to watch once the
title is in a library that person can open.

Deleting a request in Pley removes nothing from Radarr or Sonarr.

## If it doesn't work

- **"Couldn't send".** Radarr or Sonarr refused the title or didn't answer. The
  request says why. Fix it, then choose **Try again**. A missing quality profile
  or root folder in **Settings → Requests** is a common cause.
- **"TMDB refused this server's key".** Check the key in **Settings →
  Metadata**.
- **"You've asked for all the movies you can for now".** You reached the 7-day
  limit. Ask again later, or ask an administrator to raise it.
- **It downloaded, but the request isn't ready.** The title isn't in a library
  yet. See [Missing or wrong titles](../troubleshooting/library.md).

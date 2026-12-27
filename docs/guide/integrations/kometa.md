# Use Kometa with Pley

Kometa makes collections in Pley and puts overlays on its posters. You need
[Kometa](https://kometa.wiki) and an administrator's account in Pley, for the
token.

## What works

- Collections, also smart ones, with their order, posters and labels
- Overlays on posters
- Titles, summaries, release dates, studios, content ratings, genres and labels
- Which collections show on Home and Recommended
- Playlists for your own account

**What doesn't:**

- Collections and overlays by audio or subtitle language, HDR, Dolby Vision, country or network
- Collections of shows by resolution
- Critic and audience ratings, cast, countries, editions and dates added
- Collection modes, such as hiding a collection's titles
- `sync_to_users`, `plex_watchlist` and Plex Pass features

When Kometa asks for something Pley can't do, it reports an error for that
collection and continues with the others.

## Set it up

1. In Pley, [make a token](../integrations.md#make-a-token) with **See
   everyone's activity** and **Manage libraries**. Kometa needs both.
2. In Kometa's `config.yml`, put Pley's address and the token under `plex`.
   Under `libraries`, use the names your libraries have in Pley, letter for
   letter:

   ```yaml title="config.yml"
   plex:
     url: http://192.168.1.10:7539
     token: YOUR_TOKEN

   tmdb:
     apikey: YOUR_TMDB_KEY

   libraries:
     Movies:
       collection_files:
         - default: imdb
   ```

   Kometa needs a TMDB key of its own here, even if Pley has one. It can be the
   same key.
3. Decide who makes the [franchise collections](#franchise-collections).
4. Run Kometa once for one library. With Docker:

   ```sh
   docker run --rm -it -v /srv/kometa:/config kometateam/kometa --run-libraries "Movies"
   ```

   Replace `/srv/kometa` with the folder that holds `config.yml`. The new
   collections appear on the library's **Collections** tab in Pley.
5. Add what else you want, such as `overlay_files` beside `collection_files` for
   overlays: [Kometa's wiki](https://kometa.wiki) lists the files that come with it.
   Then leave out `--run-libraries` and start it with `-d` in place of `--rm -it`.
   Kometa keeps running, and updates Pley every day at 5:00.

### If you use Kometa with Plex already

1. In `config.yml`, change `url`, `token` and any library name that differs.
2. Set `clean_bundles` and `optimize` to `false`. Pley has no such jobs, and
   Kometa reports errors.

Overlays don't come over with the [import from Plex](../moving-from-plex.md).
Kometa draws them again on its next run.

## Franchise collections

Pley makes collections of movie series from TMDB, and so does Kometa's
`franchise` file. With both, you get two of each. Keep one:

- **Kometa's**: [turn off Pley's](../libraries/collections.md#turn-off-collections-from-tmdb)
  for the movie library. This deletes the ones Pley made, with your changes to
  them.
- **Pley's**: leave `franchise` out of `collection_files`.

## If it doesn't work

- **"Plex Token is read only".** The token lacks **Manage libraries**. Make a
  new one with both permissions.
- **"Plex token is invalid".** The token was revoked or ended, or Kometa runs at
  an address that its **Only from** leaves out.
- **"Plex Library … not found".** The name in `config.yml` isn't the library's
  name in Pley. The message lists the ones Kometa found.
- **"Pley can't filter by …".** That collection or overlay needs something Pley
  doesn't have, such as HDR or a language. Remove it from your files.

# Use Pley's API

Build an app or a script on the same HTTP API that Pley's own apps use. The
[API reference](https://pley.media/docs/api/reference/) lists every request and
answer, and has an OpenAPI file to make a client from. Tools made for Plex or
Jellyfin use [other APIs](compatibility.md).

The commands here are for bash or zsh, with curl and OpenSSL. Set your server's
address first:

```sh
PLEY=http://192.168.1.10:7539
```

Away from home, use its `https` address, so nobody can read your tokens on the way.

## Sign in with OAuth

Apps and scripts sign in with OAuth 2.1. The person signs in on their own server's page
and chooses **Allow**, and your app gets a token that can do only what they allowed.

For a script of your own, sign in once in a browser. The script can then
[renew its tokens](#keep-someone-signed-in) for up to a year, if it does so at least
every 90 days.

The **Tokens for other apps** in **Account** are for Plex and Jellyfin tools, and don't
work here.

### Allow apps by other publishers

An administrator has to turn on **Settings → Server → Apps → Apps by other
publishers** first. Then anyone with an account can allow an app for their own
profile. Turning it off signs all of those apps out.

People can sign your app out in **Account → Profile and Security → Apps**.

### Describe your app

You don't register your app, and it has no client secret. Put a JSON file on a website
you control. The file's address is your app's client ID.

```json title="https://apps.example.com/shelf/client.json"
{
  "client_id": "https://apps.example.com/shelf/client.json",
  "client_name": "Shelf",
  "redirect_uris": [
    "http://127.0.0.1/callback",
    "com.example.apps:/callback"
  ],
  "grant_types": ["authorization_code", "refresh_token"],
  "response_types": ["code"],
  "token_endpoint_auth_method": "none",
  "scope": "library play"
}
```

| Part | Rule |
|---|---|
| The address | `https`, with a path, on a different domain from the Pley server. No port, query or fragment |
| The answer | Status 200 without a redirect, as `application/json`, 5,120 bytes at most |
| `client_id` | The file's own address, exactly |
| `client_name` | Up to 64 characters. The sign-in page shows the file's host first, then this name |
| `redirect_uris` | 1 to 10 return addresses |
| `grant_types` | Without `refresh_token`, people have to sign in again every hour |
| `scope` | The most your app can [ask for](#ask-for-scopes) |

Return addresses depend on what you make:

- **An app or script on a computer**: `http://127.0.0.1/…` or `http://[::1]/…`. You
  can add any port when you sign someone in. `localhost` doesn't work.
- **An app on a phone**: a scheme that is your host backwards, like
  `com.example.apps:/callback` for `apps.example.com`.
- **A website**: an `https` address on the same host as the file.

The file has to be on the public internet, and GitHub Pages is enough. Servers don't
read it from a home or private network. They keep a copy for as long as its `Cache-Control` says, from 5
minutes to 24 hours.

### Sign someone in

1. Make a secret for this sign-in, its SHA-256 challenge, and a random `state`:

   ```sh
   CLIENT_ID=https://apps.example.com/shelf/client.json
   REDIRECT=http://127.0.0.1:8123/callback
   VERIFIER=$(openssl rand -hex 32)
   CHALLENGE=$(printf %s "$VERIFIER" | openssl dgst -sha256 -binary |
     base64 | tr '+/' '-_' | tr -d '=')
   STATE=$(openssl rand -hex 16)
   ```

2. Open this address in the person's browser. They sign in, then allow or refuse your
   app:

   ```sh
   echo "$PLEY/oauth/authorize?response_type=code&client_id=$CLIENT_ID&redirect_uri=$REDIRECT&code_challenge=$CHALLENGE&code_challenge_method=S256&scope=library%20play&state=$STATE"
   ```

   ![Pley's page asking whether to allow the app Shelf from apps.example.com to see libraries and play titles](../../images/guide/consent.webp)

3. The browser then goes to your return address, with a `code`. If you're trying this
   by hand, the browser shows an error there. Copy the `code` from its address bar.

   ```text
   http://127.0.0.1:8123/callback?code=5AWgmFj4…&state=1ba13b70…&iss=http%3A%2F%2F192.168.1.10%3A7539
   ```

   Stop if `state` isn't the one you made, or `iss` isn't the server you asked. If the
   person refused, you get `error=access_denied` and no `code`.

4. Trade the code for tokens within 60 seconds. Put it in place of `CODE`. It works
   once.

   ```sh
   curl "$PLEY/api/oauth/token" \
     -d grant_type=authorization_code \
     -d client_id="$CLIENT_ID" \
     -d code_verifier="$VERIFIER" \
     -d code=CODE
   ```

You get two tokens. Put them in `ACCESS_TOKEN` and `REFRESH_TOKEN`, which the next
commands use:

```json
{
  "access_token": "pley_at_Ht0KHZFP…",
  "token_type": "Bearer",
  "expires_in": 3600,
  "refresh_token": "pley_rt_8zFRyCkL…",
  "scope": "library play",
  "server_id": "526805b05d304ded85395c656b280fad41280e66",
  "proof_id": "1",
  "proof_key": "HwfhKqU5…"
}
```

`server_id` stays the same when the server's address changes. You can ignore `proof_id`
and `proof_key`: they let an app check that an address still leads to the same server.

If you use an OAuth library, it finds the sign-in page and the token endpoint at
`GET /.well-known/oauth-authorization-server`. Signing in with a code at `/link` is
only for Pley's own apps. Yours always needs a browser.

### Keep someone signed in

An access token lasts an hour. Use the refresh token to get a new pair:

```sh
curl "$PLEY/api/oauth/token" \
  -d grant_type=refresh_token \
  -d client_id="$CLIENT_ID" \
  -d refresh_token="$REFRESH_TOKEN"
```

Save the new refresh token right away. Each one works once, and using an old one again
signs the app out. So never refresh twice at the same time.

People have to sign in again after 90 days without a refresh, a year after they allowed
the app, and when they change their password or sign out everywhere.

To sign out, send either token to `/api/oauth/revoke`:

```sh
curl "$PLEY/api/oauth/revoke" \
  -d client_id="$CLIENT_ID" \
  -d token="$REFRESH_TOKEN"
```

### Ask for scopes

Ask only for what your app needs, with spaces between scopes. The person allows all of
it or nothing. If you don't ask for any, you get `library`.

| Scope | What it allows |
|---|---|
| `library` | See the profile's libraries, playlists and watch history; search, Home, live events, and Live TV's channels and guide |
| `play` | Play titles and channels; save the place, watched marks, ratings, track choices and My List; add subtitles; record; control the profile's other players |
| `playlists` | Make, change and delete the profile's playlists |
| `requests` | Ask for movies and shows, and follow those requests |
| `activity` | See the profile's own streams, and stop them |

The scopes `profiles`, `approvals` and `server` are only for Pley's own apps. Your app
never gets administrator rights, even when an administrator signs in.

### Act for a profile

Your app works as the profile that allowed it, with its libraries, history, playlists
and age limit. `GET /api/auth/me` says which profile that is. For another profile, sign
in again and keep its tokens apart.

## Make the first request

```sh
curl "$PLEY/api/libraries" -H "Authorization: Bearer $ACCESS_TOKEN"
```

```json
[
  {
    "id": 1,
    "name": "Movies",
    "kind": "movies",
    "paths": [],
    "mixed": false,
    "item_count": 3,
    "created_at": 1798258108,
    "scanned_at": 1798258108,
    "scanning": false,
    "tmdb_collections": true
  }
]
```

Always send the token in the `Authorization` header. A web page can't call the API from
its visitor's browser: call it from your own server.

| To | Send |
|---|---|
| Get the rows of Home | `GET /api/hubs/home` |
| Get a library's titles | `GET /api/libraries/{id}/items` |
| Get one title with its files | `GET /api/items/{id}` |
| Get a show's seasons, or a season's episodes | `GET /api/items/{id}/children` |
| Find titles by a word | `GET /api/search?q=orbit` |
| Play a title | `POST /api/playback`. [API.md](../../API.md#playback) explains what a player has to do |
| Pick the version a profile plays | `PUT /api/items/{id}/version` with `{"file_id": 78}` |
| Save the profile's rating, 0 to 10 | `PUT /api/items/{id}/rating` with `{"rating": 8}` |

Pictures, like the one at `poster_url`, need the token too. Audiobooks are left out
unless your app sends the header `X-Pley-Features: audiobooks`.

## Page through long lists

`GET /api/libraries/{id}/items` and `GET /api/history` take `offset` and `limit`.
`total` counts everything that matches:

```sh
curl "$PLEY/api/libraries/1/items?offset=0&limit=50" \
  -H "Authorization: Bearer $ACCESS_TOKEN"
```

Without `limit`, you get all of a library's titles, or the last 50 plays of the history
(200 at most). A library's answer has an `ETag`. Send it back in `If-None-Match`, and
you get `304` if nothing has changed.

## Handle errors

An error has an HTTP status and usually a JSON body. Check the status and `code` in
your app. `message` is for people, and its words can change.

```json
{ "code": "not_found", "message": "item 999 not found" }
```

| Status | `code` | What to do |
|---|---|---|
| 401 | `unauthorized` | Refresh the token. If you can't, sign in again |
| 403 | `insufficient_scope` | Ask for the scope named in the `WWW-Authenticate` header. If it names none, your app can't do this |
| 404 | `not_found` | It doesn't exist, or this profile can't see it |
| 409 | `conflict` | Read what is there and try again |
| 409 | `video_not_converted` | The server doesn't convert video, and this device can't play the file as it is |
| 410 | `session_stopped` | Someone stopped the playback. Show `message` if there is one, and don't start it again |
| 429 | `too_many_requests` | Wait a while, then try again. If 16 event streams are open, close one first |
| 503 | `unavailable` | The server is busy. Try again later |

A badly written request can get 400, 413, 415 or 422 in plain text. The token endpoint
uses OAuth's own errors, like `{"error": "invalid_grant"}`.

## Follow live events

`GET /api/events` stays open and tells you what changes, as server-sent events:

```sh
curl -N "$PLEY/api/events" -H "Authorization: Bearer $ACCESS_TOKEN"
```

```text
data: {"type":"scan_started","library_id":1}

data: {"type":"library_changed","library_id":1}

data: {"type":"user_state_changed","item_ids":[2],"children":false}
```

You get events for your own profile and the libraries it can open. Events you miss
while disconnected aren't sent later, so read your data again when you reconnect. The
stream ends when the access token does. One token can keep 16 streams open.

## Allow for changes

- Newer servers can add fields, values, events and error codes. Skip the ones your app
  doesn't know.
- An `id` is never used again, even after a title is deleted.
- Times are Unix seconds. Fields that end in `_ms` are milliseconds.

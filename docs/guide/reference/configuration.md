# Pley's configuration file, variables and command line

The Pley server reads its port, its folders and where FFmpeg is when it starts. Set
them in a file named `pley.toml`, in environment variables or on the command line.
Everything else, the server's name included, is in the web app: see
[Every setting](settings.md).

## Which one wins

1. The command line
2. An environment variable
3. `pley.toml`
4. The default

What you set on the command line or in a variable is locked in the web app. To
apply a change, [restart Pley](../server/backups.md#stop-start-or-restart-pley).

## The pley.toml file

Put `pley.toml` in the [data folder](data-folder.md#where-it-is), or give another
place with `--config`. In Docker, the data folder is the one mounted as `/config`.
Every key is optional.

```toml title="pley.toml"
bind = "0.0.0.0:7539"
transcode_dir = "/srv/transcode"
recordings_dir = "/srv/recordings"
```

- A misspelled key or a missing quote keeps Pley from starting. The log names the
  line.
- Write whole paths. On Windows, use `/` in them, as in `"D:/transcode"`.
- **Settings → Network** and **Settings → Transcoder → Transcode folder** write to
  this file too. They keep your other lines and comments.

[pley.example.toml](../../../pley.example.toml) has a commented example of most
keys.

## Folders

| `pley.toml` | Flag | Variable | What it is |
|---|---|---|---|
| Not in the file | `--config`, `-c` | `PLEY_CONFIG` | The configuration file. `pley.toml` in the data folder by default |
| `data_dir` | `--data-dir` | `PLEY_DATA_DIR` | The [data folder](data-folder.md#where-it-is), which has a default on each system |
| `transcode_dir` | `--transcode-dir` | `PLEY_TRANSCODE_DIR` | Converted video. `transcode` in the data folder by default, and whenever this one can't be used |
| `recordings_dir` | `--recordings-dir` | `PLEY_RECORDINGS_DIR` | [Live TV recordings](../live-tv/recordings.md), unless Live TV's settings name a folder. `recordings` in the data folder by default |

## Network

To change the port, use **Settings → Network → Port**, or `bind` below. In Docker,
[change the published port](#where-to-set-variables) instead. Pley's apps look for
the server on 7539 only: with another port, type it in them, as in
`192.168.1.10:8000`.

| `pley.toml` | Flag | Variable | What it is |
|---|---|---|---|
| `bind` | `--bind` | `PLEY_BIND` | Where Pley listens. `0.0.0.0:7539` by default, which is every network |
| `plex_bind` | `--plex-bind` | `PLEY_PLEX_BIND` | The Plex-compatible API: `web` (Pley's port, the default), `off`, or an address such as `0.0.0.0:32400` |
| `jellyfin_bind` | `--jellyfin-bind` | `PLEY_JELLYFIN_BIND` | The Jellyfin-compatible API: `web` (the default), `off`, or an address such as `0.0.0.0:8096` |
| `discovery` | `--no-discovery` | `PLEY_NO_DISCOVERY` | Whether Pley's apps find the server by themselves. `true` by default. The flag and the variable turn it off, and Bonjour with it |
| `bonjour` | `--no-bonjour` | `PLEY_NO_BONJOUR` | Whether Apple devices find it by Bonjour. `false` by default. The flag and the variable keep it off |
| `bonjour_adapters` | none | none | The networks Bonjour is used on, as a list: `["Ethernet"]`. All that Pley listens on by default, except Tailscale's |
| `bonjour_host_name` | none | none | The name before `.local`. Letters, digits and hyphens, 63 at most |

`bind` takes a port alone (`8000`), an address with a port, or several separated by
commas:

```toml title="pley.toml"
bind = "127.0.0.1:7539, 192.168.1.10:7539"
```

Pley must be able to use the first when it starts. It tries the others again every
30 seconds.

## FFmpeg and the transcoder

| `pley.toml` | Flag | Variable | What it is |
|---|---|---|---|
| `ffmpeg` | `--ffmpeg` | `PLEY_FFMPEG` | The FFmpeg program. By default the one that came with Pley, or the system's |
| `ffprobe` | `--ffprobe` | `PLEY_FFPROBE` | FFmpeg's `ffprobe`. Same default |
| `transcoder_path` | `--transcoder-path` | `PLEY_TRANSCODER_PATH` | The `pley-transcoder` program. By default the one beside `pley` |
| `transcoder_max_jobs` | none | none | The most conversions at once, whatever the web app's limits say. 8 by default |
| `transcoder_url` | `--transcoder-url` | `PLEY_TRANSCODER_URL` | A transcoder [on another computer](../server/transcoding.md#convert-on-another-computer), such as `http://192.168.1.20:7540` |
| `transcoder_token` | `--transcoder-token` | `PLEY_TRANSCODER_TOKEN` | The password shared with that transcoder, at least 16 characters |
| Not in the file | none | `PLEY_VAAPI_DEVICE` | On Linux, which Intel or AMD graphics card to use, such as `/dev/dri/renderD129`. By default the first |

## Other options

| `pley.toml` | Flag | Variable | What it is |
|---|---|---|---|
| Not in the file | `--log` | `PLEY_LOG` | How much goes in the log: `error`, `warn`, `info` (the default), `debug` or `trace` |
| Not in the file | `--no-tray` | `PLEY_NO_TRAY` | No icon in the notification area or the menu bar |
| `web_dir` | `--web-dir` | `PLEY_WEB_DIR` | A folder to serve the web app from, instead of the one built in |

Variables that turn something off take `true`, as in `PLEY_NO_TRAY=true`.

## Where to set variables

<!-- tabs -->

#### Docker

The image already sets `PLEY_DATA_DIR` to `/config` and `PLEY_BIND` to
`0.0.0.0:7539`. To use another port, change the published one, as in `"8000:7539"`.
Add other variables under `environment:`, like `PLEY_LOG` here:

```yaml title="compose.yaml"
    environment:
      PUID: 1000
      PGID: 1000
      PLEY_LOG: debug
```

`PUID` and `PGID` are the user and group Pley runs as, 1000 by default.

#### Unraid

Click Pley's icon and choose **Edit**, then **Add another Path, Port, Variable,
Label or Device**. Set **Config Type** to **Variable**, **Key** to the variable's
name and **Value** to its value.

#### Linux service

Run `sudo systemctl edit pley`, add the variables and restart Pley with
`sudo systemctl restart pley`:

```ini
[Service]
Environment=PLEY_LOG=debug
```

#### Windows, Mac, Synology

Use `pley.toml`. For the log, turn on **Settings → Troubleshooting → Debug log** in
the web app.

<!-- /tabs -->

## Commands

| Command | What it does |
|---|---|
| `pley` or `pley serve` | Starts the server |
| `pley reset-password <user>` | Sets a new password. `--admin` also makes the account an administrator. See [You forgot your password](../troubleshooting/connection.md#you-forgot-your-password) |
| `pley health` | Succeeds if the server on this computer answers. Docker uses it for the container's health |
| `pley save-config` | Writes the options before it to `pley.toml`, as in `pley --bind 8000 save-config` |
| `pley service install` | Windows: installs Pley as a service, or updates it |
| `pley service start`, `stop`, `uninstall` | Windows: starts, stops or removes the service. Its data stays |
| `pley --help`, `pley --version` | Lists the options, or shows the version |

`save-config` takes `--bind`, `--plex-bind`, `--jellyfin-bind`, `--transcode-dir`,
`--ffmpeg`, `--ffprobe`, `--no-discovery` and `--no-bonjour`. Add `--data-dir` if your
data folder isn't the default one.

On Windows, the installer does what `pley service install` does.
`pley service install --help` lists its options, and `--dry-run` shows what it
would change.

## pley-transcoder options

Pley starts `pley-transcoder` by itself and gives it its folders and limits. You
need these only to run it
[on another computer](../server/transcoding.md#convert-on-another-computer).

| Flag | Variable | What it is |
|---|---|---|
| `--listen` | `PLEY_TRANSCODER_LISTEN` | Address and port. `127.0.0.1:7540` by default |
| `--token` | `PLEY_TRANSCODER_TOKEN` | The shared password. Required when it listens on the network. Prefer the variable: other users of the computer can see the command line |
| `--work-dir` | `PLEY_TRANSCODER_WORK_DIR` | Where converted video goes. By default `pley-transcoder` in your user's cache folder |
| `--ffmpeg`, `--ffprobe` | `PLEY_FFMPEG`, `PLEY_FFPROBE` | The FFmpeg programs |
| `--max-jobs` | `PLEY_TRANSCODER_MAX_JOBS` | The most conversions at once. 8 by default |
| `--max-hw-jobs` | `PLEY_TRANSCODER_MAX_HW_JOBS` | How many of them use the graphics card. 8 by default. The rest use the processor |
| `--max-previews` | `PLEY_TRANSCODER_MAX_PREVIEWS` | Files whose seek previews are made at once, 1 to 16. 5 by default, 1 on a Mac |
| `--probe-concurrency` | none | Files looked into at once. 8 by default |
| `--cpu-decode` | `PLEY_TRANSCODER_CPU_DECODE` | `auto` (the default) lets the processor decode HDR video when the graphics card falls behind. `never` doesn't |
| `--redetect` | none | Tests the graphics card again instead of using the last result |
| `--log` | `PLEY_LOG` | As for the server |

`PLEY_TRANSCODER_MAX_HW_JOBS`, `PLEY_TRANSCODER_MAX_PREVIEWS` and
`PLEY_TRANSCODER_CPU_DECODE` also work when set for the Pley server, which passes
them on.

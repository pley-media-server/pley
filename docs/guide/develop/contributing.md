# Build and contribute

Run Pley from its source, change it, and send the change to the project on
[GitHub](https://github.com/pley-media-server/pley). To
[correct a translation](#correct-a-translation) or [report a bug](#report-a-bug),
you install nothing.

## Install what you need

| Tool | For |
|---|---|
| Git and a C compiler | Getting the source, and building the server |
| [Rust](https://rustup.rs) 1.95 or newer | The server and the transcoder |
| [Bun](https://bun.sh) 1.4 or newer | The web app |
| FFmpeg 7.1 or newer with ffprobe, on your `PATH`. 9 is best | Reading and converting media |

On Windows, the C compiler is in Visual Studio's C++ build tools, which Rust's
installer offers to add. Some apps need more: JDK 17 or newer for Android, Python for
Kodi, Node.js 22 or newer for Roku, and the .NET 8 SDK for **Pley (native)**, the
second Samsung app.

## Run it from source

1. Get the source:

   ```sh
   git clone https://github.com/pley-media-server/pley
   cd pley
   ```

2. Build the web app, then the server and the transcoder. On Windows, run these in
   PowerShell, not Git Bash.

   ```sh
   bun install
   bun run build
   cargo build
   ```

3. Start the server with a data folder of its own:

   ```sh
   ./target/debug/pley --data-dir ./data
   ```

   On Windows:

   ```powershell
   .\target\debug\pley.exe --data-dir .\data
   ```

   If another Pley server runs on this computer, both want port 7539. Stop the other
   one, or add `--bind 127.0.0.1:7540` to the command.

4. Open the address with `/setup` that the server prints, and create the
   administrator account. The address already has the setup code.

To work on the web app, leave the server running and start `bun run dev` in another
terminal. `http://localhost:5173` then shows each change as you save it. It always
talks to the server on port 7539.

## Build the Docker image

With Docker and its Compose plugin, on Linux or a Mac, in the folder you cloned:

```sh
cd deploy/docker
./setup.sh
```

The script builds the image, which takes several minutes, and starts Pley. Only
this computer can open it, at `http://127.0.0.1:7539`, because the setup is made to
sit behind a reverse proxy.
[Its README](../../../deploy/docker/README.md#compose-from-a-checkout) has the
settings, and the steps for Windows.

## Check a change

Before you send a change, run its commands in the folder shown. GitHub runs them too.

| What you changed | Folder | Command |
|---|---|---|
| Server or transcoder | The repository | `cargo fmt --all`, `cargo clippy --workspace --all-targets`, `cargo test --workspace` |
| Web or desktop app | The repository | `bun run check` |
| Samsung app | The repository | `bun run tv:check`, and for **Pley (native)** `dotnet test apps/tizen-native/test/Pley.Tv.Core.Tests` |
| LG app | `apps/webos` | `cargo fmt --all`, `cargo clippy --workspace --all-targets`, `cargo test --workspace` |
| Android app | `apps/android` | `./gradlew testDebugUnitTest lintDebug` |
| Kodi add-on | `apps/kodi` | `python -m unittest discover -s tests` |
| Roku app | `apps/roku` | `bun install && bun run check` |
| Documentation, or an app's English words | The repository | `bun scripts/check-spelling.mjs`, and for documentation `bun scripts/check-docs.mjs` |

[DEVELOPMENT.md](../../DEVELOPMENT.md) explains how the parts fit together and has
the commands for each app's packages. [AGENTS.md](../../../AGENTS.md) has the rules
for code, licenses and security that every change follows.

## Send a change

1. Fork the repository, and make a branch named for the change, such as
   `fix/server_address_input`.
2. Add what the change needs: tests, a line under `## [Unreleased]` in the
   `CHANGELOG.md` of each app that changes, and its documentation. What people can
   see goes in its page of `docs/guide`, and a new page in `docs/guide/pages.json`
   too. A change to the API goes in `apps/server/openapi` and `docs/API.md`.
3. Put any new words in all ten languages, as below.
4. Open a pull request with a short title that starts with the area, such as
   `web: Playlists can be renamed`. Say why, what changed, and what you tested. If
   people can see the change, add a picture from before and after.

Opening a pull request accepts the
[Contributor License Agreement](../../../CLA.md). You keep the copyright to your
work. It is released under Pley's license, the GNU AGPL version 3, and the agreement
also lets Pley's maintainer license it under other terms. The Kodi add-on is under
the GPL, version 2 or later.

## Correct a translation

Pley is in English, French, Spanish, German, Polish, Turkish, Simplified and
Traditional Chinese, Japanese and Korean. Each part keeps its words in files, one set
for each language:

| Part | Where its words are |
|---|---|
| Web app | `apps/web/src/i18n/locales/` |
| Desktop app | `apps/desktop/src/locales/` |
| Server | `apps/server/locales/` |
| Samsung app | `packages/tv/src/i18n/locales/`, and for **Pley (native)** `apps/tizen-native/src/Pley.Tv.Core/Locales/` |
| LG app | `apps/webos/crates/i18n/locales/` |
| Android app | `strings_….xml` files under `apps/android`, in a `values-` folder for each language, such as `values-fr` |
| Kodi add-on | `apps/kodi/plugin.video.pley/resources/language/` |
| Roku app | `apps/roku/locales/` |

1. Search your language's files for the words you see in Pley.
2. Change the text. Leave the name of the entry as it is, and what stands for a value,
   such as `{{name}}` or `%s`. The English file has the same entry.
3. Look for the same words in the other apps, so that they all say the same.
4. Open a pull request with the change. GitHub can do all of this in the browser: open
   the file there and choose the pencil.

## Report a bug

1. Look for the problem in [Find your problem](../troubleshooting.md), and among the
   [open issues](https://github.com/pley-media-server/pley/issues).
2. If you run the server, make a report as in
   [Ask for help](../troubleshooting.md#ask-for-help).
3. Open an issue with what you did, what happened, what you expected, your device,
   and the versions of the app and the server.

> [!IMPORTANT]
> Report a security problem privately: open the repository's **Security** tab on
> GitHub and choose **Report a vulnerability**. Don't open an issue for it.

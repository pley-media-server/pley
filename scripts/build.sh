#!/usr/bin/env sh
# Release build: web UI + both binaries + licensing files.
#   ./scripts/build.sh [--skip-web] [--target <rust target triple>] [--archive]
# Output: dist/pley-server-<version>-<os>-<arch>/ (plus a .tar.gz with --archive,
# and on macOS PleyServer.app on a .dmg, from scripts/build-app.sh)
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/apps/server/Cargo.toml" | head -n1)

skip_web=0
target=""
archive=0
while [ $# -gt 0 ]; do
    case "$1" in
        --skip-web) skip_web=1 ;;
        --target) target=$2; shift ;;
        --archive) archive=1 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done

if [ "$skip_web" = 0 ]; then
    (cd "$root" && { [ -d node_modules ] || bun install --frozen-lockfile; } && bun run --cwd apps/web build)
fi
touch "$root/apps/server/src/web.rs"   # re-embed the fresh UI build

if [ -n "$target" ]; then
    # PLEY_ZIGBUILD=1 cross-compiles with cargo-zigbuild (a Mac building the
    # static Linux binaries for the Synology package, say).
    build=build
    [ -n "${PLEY_ZIGBUILD:-}" ] && build=zigbuild
    (cd "$root" && cargo $build --release --locked --target "$target" -p pley-server -p pley-transcoder)
    bin="$root/target/$target/release"
    case "$target" in
        *-apple-darwin) os=macos ;;
        *-linux-*) os=linux ;;
        *) os=$(echo "$target" | cut -d- -f3) ;;
    esac
    arch=$(echo "$target" | cut -d- -f1)
    # A musl build is static: it runs on a Linux whose glibc is too old for
    # the other archive, such as a Synology NAS (deploy/synology).
    case "$target" in
        *-linux-musl) static=-static ;;
    esac
else
    (cd "$root" && cargo build --release --locked -p pley-server -p pley-transcoder)
    bin="$root/target/release"
    os=$(uname -s | tr '[:upper:]' '[:lower:]')
    [ "$os" = darwin ] && os=macos
    arch=$(uname -m)
fi
case "$arch" in
    aarch64) arch=arm64 ;;
    amd64) arch=x86_64 ;;
esac

name="pley-server-$version-$os-$arch${static:-}"
out="$root/dist/$name"
rm -rf "$out" && mkdir -p "$out"
cp "$bin/pley" "$bin/pley-transcoder" "$out/"
cp "$root/LICENSE" "$out/LICENSE.txt"
cp "$root/LICENSING.md" "$root/README.md" "$root/pley.example.toml" "$out/"
# Running it as a service (deploy/README.md).
case "$os" in
    linux) cp "$root/deploy/systemd/pley.service" "$out/" ;;
    macos) cp "$root/deploy/launchd/pley.plist" "$out/" ;;
esac

if [ "$archive" = 1 ]; then
    tar -C "$root/dist" -czf "$root/dist/$name.tar.gz" "$name"
    echo "wrote dist/$name.tar.gz"
    if [ "$os" = macos ]; then
        "$root/scripts/build-app.sh" "$out" "$root/dist"
    fi
fi
echo "release ready in $out"

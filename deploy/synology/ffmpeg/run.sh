#!/bin/sh
# Runs the program of this name in ../libexec with the C library, libraries,
# GPU drivers and fonts beside it, and none of DSM's.
dir=${0%/*}/..
export LIBVA_DRIVERS_PATH="$dir/lib/dri"
export VK_DRIVER_FILES="$dir/lib/vulkan/intel_icd.json"
export ONEVPL_SEARCH_PATH="$dir/lib"
export GCONV_PATH="$dir/lib/gconv"
export FONTCONFIG_FILE="$dir/fonts/fonts.conf"
exec "$dir/lib/ld-linux-x86-64.so.2" --library-path "$dir/lib" "$dir/libexec/${0##*/}" "$@"

#!/bin/sh
# Puts FFmpeg in a folder with all it runs with (Dockerfile):
#   bin       ffmpeg and ffprobe, which start the programs in libexec (run.sh)
#   lib       their libraries, the C library and its loader, and the drivers
#   fonts     for subtitles that name none of their own
#   doc       the licenses, FFmpeg's and libplacebo's sources, and packages.txt,
#             which says where the other sources are
set -eu
out=$1
here=$(dirname "$0")
system=/usr/lib/x86_64-linux-gnu
mkdir -p "$out/bin" "$out/libexec" "$out/lib/dri" "$out/lib/vulkan" "$out/fonts" "$out/doc/licenses"

# The Debian files that go in, for their packages' licenses.
files=$(mktemp)
take() {
    cp -L "$1" "$2"
    echo "$1" >> "$files"
}

cp /usr/local/bin/ffmpeg /usr/local/bin/ffprobe "$out/libexec/"
for program in ffmpeg ffprobe; do
    cp "$here/run.sh" "$out/bin/$program"
    chmod 755 "$out/bin/$program"
done

# What FFmpeg opens by name rather than links: the drivers for VAAPI, Vulkan
# and Quick Sync, and the Vulkan loader.
take "$system/dri/iHD_drv_video.so" "$out/lib/dri/"
take "$system/libvulkan_intel.so" "$out/lib/vulkan/"
sed 's|"library_path": ".*"|"library_path": "./libvulkan_intel.so"|' /usr/share/vulkan/icd.d/intel_icd*.json > "$out/lib/vulkan/intel_icd.json"
grep -q '"\./libvulkan_intel\.so"' "$out/lib/vulkan/intel_icd.json"
take "$system/libmfx-gen.so.1.2" "$out/lib/"
take "$system/libvulkan.so.1" "$out/lib/"

# The libraries all of these link.
ldd /usr/local/bin/ffmpeg /usr/local/bin/ffprobe "$system/dri/iHD_drv_video.so" \
    "$system/libvulkan_intel.so" "$system/libmfx-gen.so.1.2" "$system/libvulkan.so.1" > /tmp/ldd
if grep 'not found' /tmp/ldd; then exit 1; fi
awk '$2 == "=>" && $3 ~ /^\// { print $3 } $1 ~ /^\/.*ld-linux/ && $1 !~ /:$/ { print $1 }' /tmp/ldd | sort -u > /tmp/libraries
while read -r lib; do
    case "$lib" in
        /usr/local/*) cp -L "$lib" "$out/lib/" ;;
        *) take "$lib" "$out/lib/" ;;
    esac
done < /tmp/libraries

# The character sets that subtitles are converted from.
cp -R "$system/gconv" "$out/lib/"
rm -f "$out/lib/gconv/gconv-modules.cache"
find "$system/gconv" -name '*.so' >> "$files"

for font in /usr/share/fonts/truetype/dejavu/*.ttf; do take "$font" "$out/fonts/"; done
cat > "$out/fonts/fonts.conf" <<'CONF'
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<fontconfig>
  <dir prefix="relative">.</dir>
  <dir>/usr/share/fonts</dir>
  <cachedir prefix="xdg">fontconfig</cachedir>
</fontconfig>
CONF

# Licenses: FFmpeg's and libplacebo's come with their sources, Debian's
# packages with their copyright files, which name the common ones.
cp -R /usr/share/doc/ffmpeg /usr/share/doc/libplacebo "$out/doc/"
cp -RL /usr/share/common-licenses "$out/doc/licenses/common"
sort -u "$files" | while read -r file; do
    real=$(realpath "$file")
    owner=$(dpkg -S "$real" 2> /dev/null || dpkg -S "${real#/usr}")
    echo "${owner%%:*}"
done | sort -u > /tmp/packages
[ -s /tmp/packages ]
while read -r package; do
    cp -L "/usr/share/doc/$package/copyright" "$out/doc/licenses/$package.txt"
    dpkg-query -W -f '${Package} ${Version}  https://snapshot.debian.org/package/${source:Package}/${source:Version}/\n' "$package"
done < /tmp/packages > "$out/doc/packages.txt"
cp "$here/README.txt" "$out/README.txt"

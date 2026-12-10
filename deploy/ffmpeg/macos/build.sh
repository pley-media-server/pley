#!/bin/sh
# pley-ffmpeg for macOS on Apple silicon: FFmpeg with the patches in
# ../patches, its libraries built in from the release sources pinned below,
# so that ffmpeg and ffprobe need nothing but macOS's own libraries. It
# decodes, scales, tone maps (tonemap_videotoolbox, in Metal) and lays
# subtitles on (subtitles_videotoolbox, overlay_videotoolbox) without frames
# leaving the GPU, and encodes with VideoToolbox. It has libplacebo too, on
# MoltenVK (Vulkan on Metal) built in, for HDR10+ and conversions between
# HDR formats. The macOS app and archive carry it (scripts/build.sh
# --ffmpeg); README.md says how it is published.
#
#   deploy/ffmpeg/macos/build.sh <out folder> [<work folder>]
#
# It needs Xcode, for MoltenVK's projects, with the Metal toolchain
# (xcodebuild -downloadComponent MetalToolchain), Python 3, and nasm,
# pkg-config, meson, ninja, cmake, autoconf, automake and libtool
# (Homebrew's). JOBS
# limits the compilers run at once. It runs from deploy/ffmpeg/macos, or
# from the recipe in a build's source/recipe.tar.xz, unpacked.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
recipe=$(dirname "$here")

[ $# -ge 1 ] || { echo "usage: $0 <out folder> [<work folder>]" >&2; exit 2; }
[ "$(uname -s)-$(uname -m)" = Darwin-arm64 ] || { echo "pley-ffmpeg for macOS is built on a Mac with Apple silicon" >&2; exit 2; }
xcrun metal --version > /dev/null 2>&1 || {
    echo "Xcode's Metal toolchain is missing: xcodebuild -downloadComponent MetalToolchain" >&2
    exit 2
}
for tool in xcodebuild python3 unzip nasm pkg-config meson ninja cmake autoreconf automake make curl shasum; do
    command -v "$tool" > /dev/null 2>&1 || { echo "$tool is missing" >&2; exit 2; }
done
# GNU libtool, for zimg's autogen.sh: glibtoolize where Apple's libtool is first.
command -v glibtoolize > /dev/null 2>&1 || command -v libtoolize > /dev/null 2>&1 \
    || { echo "GNU libtool is missing" >&2; exit 2; }
mkdir -p "$1"
out=$(cd "$1" && pwd)
work=${2:-$(mktemp -d)}
mkdir -p "$work"
work=$(cd "$work" && pwd)

# The same FFmpeg as the Docker image's: its version and hash are read from
# the Dockerfile.
FFMPEG_VERSION=$(sed -n 's/^ARG FFMPEG_VERSION=//p' "$recipe/Dockerfile")
FFMPEG_SHA256=$(sed -n 's/^ARG FFMPEG_SHA256=//p' "$recipe/Dockerfile")

# The libraries, at releases (x264 has none: a commit of its stable
# branch), each checked against its hash.
X264_COMMIT=b35605ace3ddf7c1a5d67a2eb553f034aef41d55
X264_SHA256=6eeb82934e69fd51e043bd8c5b0d152839638d1ce7aa4eea65a3fedcf83ff224
X265_VERSION=4.2
X265_SHA256=40b1ea0453e0309f0eba934e0ddf533f8f6295966679e8894e8f1c1c8d5e1210
SVTAV1_VERSION=3.1.2
SVTAV1_SHA256=802e9bb2b14f66e8c638f54857ccb84d3536144b0ae18b9f568bbf2314d2de88
LIBVPX_VERSION=1.15.2
LIBVPX_SHA256=26fcd3db88045dee380e581862a6ef106f49b74b6396ee95c2993a260b4636aa
DAV1D_VERSION=1.5.1
DAV1D_SHA256=401813f1f89fa8fd4295805aa5284d9aed9bc7fc1fdbe554af4292f64cbabe21
LAME_VERSION=3.100
LAME_SHA256=ddfe36cab873794038ae2c1210557ad34857a4b6bdc515785d1da9e175b1da1e
OPUS_VERSION=1.5.2
OPUS_SHA256=65c1d2f78b9f2fb20082c38cbe47c951ad5839345876e46941612ee87f9a7ce1
FREETYPE_VERSION=2.13.3
FREETYPE_SHA256=0550350666d427c74daeb85d5ac7bb353acba5f76956395995311a9c6f063289
FRIBIDI_VERSION=1.0.16
FRIBIDI_SHA256=1b1cde5b235d40479e91be2f0e88a309e3214c8ab470ec8a2744d82a5a9ea05c
HARFBUZZ_VERSION=11.2.1
HARFBUZZ_SHA256=093714c8548a285094685f0bdc999e202d666b59eeb3df2ff921ab68b8336a49
LIBASS_VERSION=0.17.4
LIBASS_SHA256=78f1179b838d025e9c26e8fef33f8092f65611444ffa1bfc0cfac6a33511a05a
ZIMG_VERSION=3.0.6
ZIMG_SHA256=be89390f13a5c9b2388ce0f44a5e89364a20c1c57ce46d382b1fcc3967057577
CHROMAPRINT_VERSION=1.5.1
CHROMAPRINT_SHA256=a1aad8fa3b8b18b78d3755b3767faff9abb67242e01b478ec9a64e190f335e1c
GLSLANG_VERSION=15.4.0
GLSLANG_SHA256=b16c78e7604b9be9f546ee35ad8b6db6f39bbbbfb19e8d038b6fe2ea5bba4ff4
# MoltenVK from 1.4.1 on doesn't run Apple's GPUs out of memory in host
# image copies. Its dependencies are the commits its ExternalRevisions name,
# which the build checks.
MOLTENVK_VERSION=1.4.2
MOLTENVK_SHA256=6864db532f1dbbdb621a8d0ec13f24edae318fd9269dd3dd0cdff791334bb1cb
MVK_CEREAL=a56bad8bbb770ee266e930c95d37fff2a5be7fea
MVK_CEREAL_SHA256=12e10fb541270632f6683286ce8c7e8c321fe4addb53fa91ed498b95c1758f93
MVK_VULKAN_HEADERS=e3b1eec08173d6b825cd3ac88c885a63b621504a
MVK_VULKAN_HEADERS_SHA256=f492279345cbc10708b64fcd432b3ff6c8246a5837c4db2b649abba00cf82208
MVK_SPIRV_CROSS=6c09849fe88c48eaed08413aa022aaa136a3a057
MVK_SPIRV_CROSS_SHA256=b81b9956289950570953738e666a031ca32ff64e4fc925eba89f227c42109518
MVK_SPIRV_TOOLS=0d6fd73ca73830ccab5fa1f00ed5ed40124e2c55
MVK_SPIRV_TOOLS_SHA256=20219c0962dffb0d7644bb3116a5923cfcf0526a569baa0b2a17343dd2fa6e5d
MVK_SPIRV_HEADERS=29981f65241605e08b0ede4cfeb999fe3b723c6a
MVK_SPIRV_HEADERS_SHA256=232899f1ad4104fb5bc377b94596c7621575eee62ad9a9e8f929b63a7dd8a7ad
MVK_VULKAN_TOOLS=8c66b352925cb771f793a4d3220b1321ae0febf1
MVK_VULKAN_TOOLS_SHA256=170eaa9086812c0a8d5275e0fa320b96af4a00fa4e84eee0437650bdd54ed2a8
# libplacebo from 7.387 on works around MoltenVK's timeline semaphores,
# which tear frames under load. Its submodules are pinned with it.
LIBPLACEBO_VERSION=7.387.0
LIBPLACEBO_COMMIT=275f7dea27924cdd34ab2e6c20e448b6bc4fab65
LIBPLACEBO_SHA256=adbca47395410ada01414bc527e0103c716b9b758be857464c40e5ff0ec695be
LP_VULKAN_HEADERS=74d8a6cb930c68ef617b202c3ff3c59d919e086b
LP_VULKAN_HEADERS_SHA256=75967a8288ff16044a86d1af462b96d2e75c435937efb75f2bb4102ab0382f29
LP_FAST_FLOAT=97b54ca9e75f5303507699d27c6b4f4efe4641a1
LP_FAST_FLOAT_SHA256=2b132274539286e41f37857cac22aa8441d21bd86d55de825a3342b149f66801
LP_GLAD=73db193f853e2ee079bf3ca8a64aa2eaf6459043
LP_GLAD_SHA256=33dbeae44d8315ece57e14eba4b1b4a02ac5406d1c4f49cd20048c91522a6b9a
LP_JINJA=15206881c006c79667fe5154fe80c01c65410679
LP_JINJA_SHA256=b88a20dcc2e34072fcf4159325bc6c34cd4b29a81a8b83d15d2f28ba561da296
LP_MARKUPSAFE=297fc8e356e6836a62087949245d09a28e9f1b13
LP_MARKUPSAFE_SHA256=da7c010c9c81a66ac73036558c1fcb6212b50482f43211cd1254035b94f82414

# macOS 12 and later, as jellyfin-ffmpeg's build for the Mac.
export MACOSX_DEPLOYMENT_TARGET=12.0
prefix="$work/prefix"
src="$work/src"
sources="$work/sources"
mkdir -p "$prefix" "$src" "$sources"
# The archives this build fetched, for source/: not others a reused work
# folder may hold.
fetched="$work/fetched"
: > "$fetched"
jobs=${JOBS:-$(sysctl -n hw.ncpu)}
export CFLAGS="-O2 -mmacosx-version-min=$MACOSX_DEPLOYMENT_TARGET"
export CXXFLAGS="$CFLAGS"
export LDFLAGS="-mmacosx-version-min=$MACOSX_DEPLOYMENT_TARGET"
# Only these libraries: never Homebrew's, which would tie the programs to
# the machine that built them. The compilers find them through CPATH and
# LIBRARY_PATH, not options FFmpeg records, so that the build's folder
# doesn't show in `ffmpeg -version`.
export PKG_CONFIG_LIBDIR="$prefix/lib/pkgconfig"
export CPATH="$prefix/include"
export LIBRARY_PATH="$prefix/lib"
export PATH="$prefix/bin:$PATH"

# fetch <url> <sha256> [<name>]: into sources/ (as <name> where the URL's
# own says nothing of what it is), checked, and unpacked into src/.
fetch() {
    file="$sources/${3:-$(basename "$1")}"
    [ -f "$file" ] || curl -fsSL --retry 5 --retry-all-errors --retry-delay 10 -o "$file" "$1"
    echo "$2  $file" | shasum -a 256 -c - > /dev/null || { echo "$file doesn't have the hash in the recipe" >&2; exit 1; }
    echo "$file" >> "$fetched"
    tar -xf "$file" -C "$src"
}

# github <owner/repo> <commit> <sha256> <folder>: a commit's archive,
# fetched as fetch does and unpacked as <folder>.
github() {
    fetch "https://github.com/$1/archive/$2.tar.gz" "$3" "$(basename "$1")-$2.tar.gz"
    rm -rf "$4"
    mkdir -p "$(dirname "$4")"
    mv "$src/$(basename "$1")-$2" "$4"
}

meson_static() {
    dir=$1
    shift
    meson setup "$dir/build" "$dir" --prefix="$prefix" --libdir=lib --buildtype=release \
        --default-library=static "$@"
    ninja -C "$dir/build" -j "$jobs" install
}

fetch "https://code.videolan.org/videolan/x264/-/archive/$X264_COMMIT/x264-$X264_COMMIT.tar.bz2" "$X264_SHA256"
(cd "$src/x264-$X264_COMMIT" \
    && ./configure --prefix="$prefix" --enable-static --enable-pic --disable-cli --disable-lavf --disable-swscale \
    && make -j "$jobs" install)

# x265 in 8, 10 and 12 bits, in one library, as FFmpeg's libx265 encodes
# all three.
fetch "https://bitbucket.org/multicoreware/x265_git/downloads/x265_$X265_VERSION.tar.gz" "$X265_SHA256"
x265="$src/x265_$X265_VERSION"
x265_cmake() {
    cmake -S "$x265/source" -B "$x265/$1" -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$prefix" \
        -DCMAKE_POLICY_VERSION_MINIMUM=3.5 -DCMAKE_OSX_DEPLOYMENT_TARGET="$MACOSX_DEPLOYMENT_TARGET" \
        -DENABLE_SHARED=OFF -DENABLE_CLI=OFF "$@"
}
x265_cmake 12bit -DHIGH_BIT_DEPTH=ON -DMAIN12=ON -DEXPORT_C_API=OFF
ninja -C "$x265/12bit" -j "$jobs"
mv "$x265/12bit/libx265.a" "$x265/12bit/libx265_main12.a"
x265_cmake 10bit -DHIGH_BIT_DEPTH=ON -DEXPORT_C_API=OFF
ninja -C "$x265/10bit" -j "$jobs"
mv "$x265/10bit/libx265.a" "$x265/10bit/libx265_main10.a"
x265_cmake 8bit -DEXTRA_LIB="$x265/10bit/libx265_main10.a;$x265/12bit/libx265_main12.a" \
    -DLINKED_10BIT=ON -DLINKED_12BIT=ON
ninja -C "$x265/8bit" -j "$jobs" install
libtool -static -o "$prefix/lib/libx265.a" "$x265/8bit/libx265.a" \
    "$x265/10bit/libx265_main10.a" "$x265/12bit/libx265_main12.a"

# SVT-AV1 and libvpx: AV1 and VP9, which the transcoder's start-up tests
# encode to find what the GPU decodes.
fetch "https://gitlab.com/AOMediaCodec/SVT-AV1/-/archive/v$SVTAV1_VERSION/SVT-AV1-v$SVTAV1_VERSION.tar.bz2" "$SVTAV1_SHA256"
cmake -S "$src/SVT-AV1-v$SVTAV1_VERSION" -B "$src/SVT-AV1-v$SVTAV1_VERSION/build" -G Ninja \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$prefix" -DCMAKE_INSTALL_LIBDIR=lib \
    -DCMAKE_OSX_DEPLOYMENT_TARGET="$MACOSX_DEPLOYMENT_TARGET" -DBUILD_SHARED_LIBS=OFF -DBUILD_APPS=OFF \
    -DBUILD_TESTING=OFF
ninja -C "$src/SVT-AV1-v$SVTAV1_VERSION/build" -j "$jobs" install

fetch "https://github.com/webmproject/libvpx/archive/refs/tags/v$LIBVPX_VERSION.tar.gz" "$LIBVPX_SHA256" \
    "libvpx-$LIBVPX_VERSION.tar.gz"
(cd "$src/libvpx-$LIBVPX_VERSION" \
    && ./configure --prefix="$prefix" --target=arm64-darwin23-gcc --enable-static --disable-shared --enable-pic \
        --enable-vp9-highbitdepth --disable-examples --disable-tools --disable-docs --disable-unit-tests \
    && make -j "$jobs" install)

fetch "https://downloads.videolan.org/pub/videolan/dav1d/$DAV1D_VERSION/dav1d-$DAV1D_VERSION.tar.xz" "$DAV1D_SHA256"
meson_static "$src/dav1d-$DAV1D_VERSION" -Denable_tools=false -Denable_tests=false

fetch "https://downloads.sourceforge.net/project/lame/lame/$LAME_VERSION/lame-$LAME_VERSION.tar.gz" "$LAME_SHA256"
# lame's symbol list names one it doesn't have, which Apple's linker refuses.
sed -i '' '/lame_init_old/d' "$src/lame-$LAME_VERSION/include/libmp3lame.sym"
(cd "$src/lame-$LAME_VERSION" \
    && ./configure --prefix="$prefix" --enable-static --disable-shared --disable-frontend --disable-decoder \
    && make -j "$jobs" install)

fetch "https://downloads.xiph.org/releases/opus/opus-$OPUS_VERSION.tar.gz" "$OPUS_SHA256"
(cd "$src/opus-$OPUS_VERSION" \
    && ./configure --prefix="$prefix" --enable-static --disable-shared --disable-doc --disable-extra-programs \
    && make -j "$jobs" install)

fetch "https://download.savannah.gnu.org/releases/freetype/freetype-$FREETYPE_VERSION.tar.xz" "$FREETYPE_SHA256"
meson_static "$src/freetype-$FREETYPE_VERSION" -Dbrotli=disabled -Dbzip2=disabled -Dharfbuzz=disabled \
    -Dpng=disabled -Dzlib=disabled -Dtests=disabled

fetch "https://github.com/fribidi/fribidi/releases/download/v$FRIBIDI_VERSION/fribidi-$FRIBIDI_VERSION.tar.xz" "$FRIBIDI_SHA256"
meson_static "$src/fribidi-$FRIBIDI_VERSION" -Ddocs=false -Dbin=false -Dtests=false

fetch "https://github.com/harfbuzz/harfbuzz/releases/download/$HARFBUZZ_VERSION/harfbuzz-$HARFBUZZ_VERSION.tar.xz" "$HARFBUZZ_SHA256"
meson_static "$src/harfbuzz-$HARFBUZZ_VERSION" -Dfreetype=enabled -Dglib=disabled -Dgobject=disabled \
    -Dcairo=disabled -Dchafa=disabled -Dicu=disabled -Dgraphite2=disabled -Dtests=disabled -Ddocs=disabled \
    -Dutilities=disabled -Dintrospection=disabled

# libass finds fonts through Core Text, macOS's own.
fetch "https://github.com/libass/libass/releases/download/$LIBASS_VERSION/libass-$LIBASS_VERSION.tar.xz" "$LIBASS_SHA256"
(cd "$src/libass-$LIBASS_VERSION" \
    && ./configure --prefix="$prefix" --enable-static --disable-shared --disable-fontconfig --enable-coretext \
        --disable-libunibreak --disable-require-system-font-provider \
    && make -j "$jobs" install)

fetch "https://github.com/sekrit-twc/zimg/archive/refs/tags/release-$ZIMG_VERSION.tar.gz" "$ZIMG_SHA256" \
    "zimg-release-$ZIMG_VERSION.tar.gz"
(cd "$src/zimg-release-$ZIMG_VERSION" \
    && ./autogen.sh \
    && ./configure --prefix="$prefix" --enable-static --disable-shared \
    && make -j "$jobs" install)

# Chromaprint with Apple's FFT (vDSP), for FFmpeg's chromaprint muxer.
fetch "https://github.com/acoustid/chromaprint/releases/download/v$CHROMAPRINT_VERSION/chromaprint-$CHROMAPRINT_VERSION.tar.gz" "$CHROMAPRINT_SHA256"
cmake -S "$src/chromaprint-$CHROMAPRINT_VERSION" -B "$src/chromaprint-$CHROMAPRINT_VERSION/build" -G Ninja \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$prefix" -DCMAKE_POLICY_VERSION_MINIMUM=3.5 \
    -DCMAKE_OSX_DEPLOYMENT_TARGET="$MACOSX_DEPLOYMENT_TARGET" -DBUILD_SHARED_LIBS=OFF -DBUILD_TOOLS=OFF \
    -DFFT_LIB=vdsp
ninja -C "$src/chromaprint-$CHROMAPRINT_VERSION/build" -j "$jobs" install
# Its pkg-config file names neither the C++ library nor Accelerate, which a
# static libchromaprint needs.
sed -i '' 's|^Libs: \(.*\)|Libs: \1 -lc++ -framework Accelerate|' "$prefix/lib/pkgconfig/libchromaprint.pc"

# MoltenVK, Vulkan on Metal, as a static library that FFmpeg links in
# (--enable-vulkan-static): no Vulkan loader or other library is looked for
# when it runs. Its dependencies go where its fetchDependencies script would
# clone them, with the generated SPIRV-Tools sources from its template, and
# its projects build them for Apple silicon alone, without the compilers'
# search paths above. It logs errors only.
fetch "https://github.com/KhronosGroup/MoltenVK/archive/refs/tags/v$MOLTENVK_VERSION.tar.gz" "$MOLTENVK_SHA256" \
    "MoltenVK-$MOLTENVK_VERSION.tar.gz"
mvk="$src/MoltenVK-$MOLTENVK_VERSION"
for pin in cereal:$MVK_CEREAL Vulkan-Headers:$MVK_VULKAN_HEADERS SPIRV-Cross:$MVK_SPIRV_CROSS \
    SPIRV-Tools:$MVK_SPIRV_TOOLS SPIRV-Headers:$MVK_SPIRV_HEADERS Vulkan-Tools:$MVK_VULKAN_TOOLS; do
    [ "$(cat "$mvk/ExternalRevisions/${pin%%:*}_repo_revision")" = "${pin#*:}" ] \
        || { echo "MoltenVK $MOLTENVK_VERSION pins another ${pin%%:*}" >&2; exit 1; }
done
github USCiLab/cereal "$MVK_CEREAL" "$MVK_CEREAL_SHA256" "$mvk/External/cereal"
github KhronosGroup/Vulkan-Headers "$MVK_VULKAN_HEADERS" "$MVK_VULKAN_HEADERS_SHA256" "$mvk/External/Vulkan-Headers"
github KhronosGroup/SPIRV-Cross "$MVK_SPIRV_CROSS" "$MVK_SPIRV_CROSS_SHA256" "$mvk/External/SPIRV-Cross"
github KhronosGroup/SPIRV-Tools "$MVK_SPIRV_TOOLS" "$MVK_SPIRV_TOOLS_SHA256" "$mvk/External/SPIRV-Tools"
github KhronosGroup/SPIRV-Headers "$MVK_SPIRV_HEADERS" "$MVK_SPIRV_HEADERS_SHA256" \
    "$mvk/External/SPIRV-Tools/external/spirv-headers"
github KhronosGroup/Vulkan-Tools "$MVK_VULKAN_TOOLS" "$MVK_VULKAN_TOOLS_SHA256" "$mvk/External/Vulkan-Tools"
unzip -o -q -d "$mvk/External/SPIRV-Tools" "$mvk/Templates/spirv-tools/build.zip"
rm -rf "$mvk/External/SPIRV-Tools/__MACOSX"
mvk_xcodebuild() {
    (cd "$mvk" && env -u CPATH -u LIBRARY_PATH -u CFLAGS -u CXXFLAGS -u LDFLAGS xcodebuild -quiet \
        ARCHS=arm64 ONLY_ACTIVE_ARCH=YES MACOSX_DEPLOYMENT_TARGET="$MACOSX_DEPLOYMENT_TARGET" "$@" build)
}
mvk_xcodebuild -project ExternalDependencies.xcodeproj -scheme ExternalDependencies-macOS \
    -derivedDataPath External/build SYMROOT=External/build OBJROOT=External/build
for lib in SPIRVCross SPIRVTools; do
    rm -rf "$mvk/External/build/Release/$lib.xcframework"
    xcodebuild -create-xcframework -output "$mvk/External/build/Release/$lib.xcframework" \
        -library "$mvk/External/build/Release/lib$lib.a" > /dev/null
done
# shellcheck disable=SC2016 # ${inherited} is Xcode's.
mvk_xcodebuild -project MoltenVKPackaging.xcodeproj -scheme "MoltenVK Package (macOS only)" \
    -derivedDataPath "$mvk/build" SYMROOT="$mvk/build" OBJROOT=build \
    'GCC_PREPROCESSOR_DEFINITIONS=${inherited} MVK_CONFIG_LOG_LEVEL=MVK_CONFIG_LOG_LEVEL_ERROR'
# The package's static library: one object, SPIRV-Cross and SPIRV-Tools in
# it. As libvulkan, which FFmpeg's configure links where it doesn't read the
# pkg-config file below (FFmpeg 9.0's check of that file can't compile).
moltenvk=$(find "$mvk/Package/Release/MoltenVK/static/MoltenVK.xcframework" -path '*macos-arm64*' -name libMoltenVK.a)
[ -f "$moltenvk" ] || { echo "MoltenVK's package has no static library for Apple silicon" >&2; exit 1; }
cp "$moltenvk" "$prefix/lib/libvulkan.a"
# What it links: Apple's frameworks and C++'s library.
moltenvk_libs="-framework Metal -framework IOSurface -framework QuartzCore -framework CoreGraphics -framework Foundation -framework IOKit -framework AppKit -lc++"

# libplacebo's archive, with its submodules. FFmpeg and libplacebo compile
# with libplacebo's Vulkan headers, with which it is tested; MoltenVK with
# its own, newer ones, of the same Vulkan 1.4, whose interface a newer
# header doesn't change.
fetch "https://code.videolan.org/videolan/libplacebo/-/archive/$LIBPLACEBO_COMMIT/libplacebo-$LIBPLACEBO_COMMIT.tar.gz" \
    "$LIBPLACEBO_SHA256"
lp="$src/libplacebo-$LIBPLACEBO_COMMIT"
github KhronosGroup/Vulkan-Headers "$LP_VULKAN_HEADERS" "$LP_VULKAN_HEADERS_SHA256" "$lp/3rdparty/Vulkan-Headers"
github fastfloat/fast_float "$LP_FAST_FLOAT" "$LP_FAST_FLOAT_SHA256" "$lp/3rdparty/fast_float"
github Dav1dde/glad "$LP_GLAD" "$LP_GLAD_SHA256" "$lp/3rdparty/glad"
github pallets/jinja "$LP_JINJA" "$LP_JINJA_SHA256" "$lp/3rdparty/jinja"
github pallets/markupsafe "$LP_MARKUPSAFE" "$LP_MARKUPSAFE_SHA256" "$lp/3rdparty/markupsafe"
rm -rf "$prefix/include/vulkan" "$prefix/include/vk_video"
cp -R "$lp/3rdparty/Vulkan-Headers/include/vulkan" "$lp/3rdparty/Vulkan-Headers/include/vk_video" "$prefix/include/"
vk_api=$(sed -n 's/^#define VK_HEADER_VERSION_COMPLETE VK_MAKE_API_VERSION(0, \([0-9]*\), \([0-9]*\), .*/\1.\2/p' \
    "$prefix/include/vulkan/vulkan_core.h")
vk_header=$(sed -n 's/^#define VK_HEADER_VERSION \([0-9]*\)$/\1/p' "$prefix/include/vulkan/vulkan_core.h")
[ -n "$vk_api" ] && [ -n "$vk_header" ] || { echo "no Vulkan version in libplacebo's headers" >&2; exit 1; }
# For libplacebo, which links Vulkan's vkGetInstanceProcAddr (vk-proc-addr).
cat > "$prefix/lib/pkgconfig/vulkan.pc" << EOF
prefix=$prefix
includedir=\${prefix}/include
Name: Vulkan
Description: MoltenVK $MOLTENVK_VERSION, Vulkan on Metal
Version: $vk_api.$vk_header
Libs: -L\${prefix}/lib -lvulkan $moltenvk_libs
Cflags: -I\${includedir}
EOF

# glslang, libplacebo's shader compiler, without SPIR-V's optimizer: so
# without SPIRV-Tools, which MoltenVK has.
fetch "https://github.com/KhronosGroup/glslang/archive/refs/tags/$GLSLANG_VERSION.tar.gz" "$GLSLANG_SHA256" \
    "glslang-$GLSLANG_VERSION.tar.gz"
cmake -S "$src/glslang-$GLSLANG_VERSION" -B "$src/glslang-$GLSLANG_VERSION/build" -G Ninja \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$prefix" -DCMAKE_INSTALL_LIBDIR=lib \
    -DCMAKE_OSX_DEPLOYMENT_TARGET="$MACOSX_DEPLOYMENT_TARGET" -DBUILD_SHARED_LIBS=OFF -DBUILD_EXTERNAL=OFF \
    -DENABLE_OPT=OFF -DENABLE_HLSL=OFF -DENABLE_GLSLANG_BINARIES=OFF -DENABLE_SPVREMAPPER=OFF -DGLSLANG_TESTS=OFF
ninja -C "$src/glslang-$GLSLANG_VERSION/build" -j "$jobs" install

# libplacebo looks for glslang's own library in the system's folders only:
# in the Vulkan SDK's too, given as this build's.
sed -i '' "s|find_library('glslang', required: required, static: static)|find_library('glslang', required: required, static: static, dirs: vulkan_lib_dirs)|" \
    "$lp/src/glsl/meson.build"
grep -q "find_library('glslang', required: required, static: static, dirs: vulkan_lib_dirs)" "$lp/src/glsl/meson.build" \
    || { echo "libplacebo looks for glslang otherwise" >&2; exit 1; }
meson_static "$lp" -Dvulkan=enabled -Dvk-proc-addr=enabled -Dvulkan-sdk="$prefix" -Dglslang=enabled \
    -Dshaderc=disabled -Dlcms=disabled -Dlibdovi=disabled -Dopengl=disabled -Dunwind=disabled \
    -Dxxhash=disabled -Ddemos=false -Dtests=false -Dbench=false -Dfuzz=false

# Each symbol in one library only: the linker takes the first it finds,
# whichever library its caller was built with.
strong() { nm -m -gU "$@" 2> /dev/null | grep ' external ' | grep -v ' weak ' | awk '{ print $NF }' | sort -u; }
strong "$prefix/lib/libvulkan.a" > "$work/moltenvk.symbols"
strong "$prefix/lib/libplacebo.a" "$prefix"/lib/libglslang*.a "$prefix/lib/libSPIRV.a" > "$work/placebo.symbols"
[ -s "$work/moltenvk.symbols" ] && [ -s "$work/placebo.symbols" ] || { echo "no symbols to compare" >&2; exit 1; }
if comm -12 "$work/moltenvk.symbols" "$work/placebo.symbols" | head -20 | grep .; then
    echo "MoltenVK and libplacebo or glslang define those both" >&2
    exit 1
fi

# FFmpeg, with the patches in their order; the build stops at one that
# doesn't apply exactly. Nothing is found by itself (--disable-autodetect):
# what it is built with is named here, macOS's own frameworks included.
# MoltenVK is under the Apache License 2.0, which the GPL takes from
# version 3 on: so is this build (--enable-version3). Of Vulkan's filters
# only libplacebo's: FFmpeg's own need a GLSL compiler, which configure
# looks for on the PATH by several names, each found here as one that
# fails.
fetch "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz" "$FFMPEG_SHA256"
ff="$src/ffmpeg-$FFMPEG_VERSION"
while read -r patch; do
    patch -d "$ff" -p1 --no-backup-if-mismatch -F0 -i "$recipe/patches/$patch" > /dev/null \
        || { echo "patches/$patch doesn't apply" >&2; exit 1; }
done < "$recipe/patches/series"
mkdir -p "$work/no-glslc"
for name in glslc glslang glslangValidator; do
    printf '#!/bin/sh\nexit 1\n' > "$work/no-glslc/$name"
    chmod +x "$work/no-glslc/$name"
done
(cd "$ff" \
    && PATH="$work/no-glslc:$PATH" ./configure --prefix=/usr/local --extra-version=pley --pkg-config-flags=--static \
        --extra-libs="$moltenvk_libs" \
        --disable-debug --disable-doc --disable-ffplay --disable-autodetect \
        --enable-gpl --enable-version3 \
        --enable-zlib --enable-bzlib --enable-iconv \
        --enable-videotoolbox --enable-audiotoolbox --enable-metal --enable-coreimage \
        --enable-libx264 --enable-libx265 --enable-libsvtav1 --enable-libvpx --enable-libdav1d \
        --enable-libmp3lame --enable-libopus \
        --enable-libass --enable-libfreetype --enable-libfribidi --enable-libharfbuzz \
        --enable-libzimg --enable-chromaprint \
        --enable-vulkan --enable-vulkan-static --enable-libplacebo \
    && make -j "$jobs")

# Nothing but macOS's own libraries, or the programs wouldn't run elsewhere.
for exe in ffmpeg ffprobe; do
    if otool -L "$ff/$exe" | tail -n +2 | awk '{ print $1 }' | grep -Ev '^/(usr/lib|System/Library)/'; then
        echo "$exe links a library macOS doesn't have" >&2
        exit 1
    fi
done
for filter in tonemap_videotoolbox overlay_videotoolbox subtitles_videotoolbox scale_vt bwdif_videotoolbox subtitles tonemap_lut tonemapx zscale libplacebo; do
    "$ff/ffmpeg" -hide_banner -filters 2> /dev/null | awk '{ print $2 }' | grep -qx "$filter" \
        || { echo "ffmpeg has no $filter" >&2; exit 1; }
done
if "$ff/ffmpeg" -hide_banner -filters 2> /dev/null | awk '{ print $2 }' | grep '_vulkan$'; then
    echo "ffmpeg has FFmpeg's own Vulkan filters, which a GLSL compiler built" >&2
    exit 1
fi

# The folder, as the Windows build's: bin, FFmpeg's license, a README and
# source, what it was built from (the sources, the recipe: the Dockerfile
# that names FFmpeg's version, the patches and this script, and FFmpeg's
# configuration), which the GPL asks to go with it.
rm -rf "$out/bin" "$out/source"
mkdir -p "$out/bin" "$out/source"
cp "$ff/ffmpeg" "$ff/ffprobe" "$out/bin/"
strip -x "$out/bin/ffmpeg" "$out/bin/ffprobe"
# Stripping drops the linker's signature, which Apple silicon needs to run them.
codesign --force --sign - "$out/bin/ffmpeg" "$out/bin/ffprobe"
cp "$ff/COPYING.GPLv3" "$out/LICENSE.txt"
cp "$here/README.txt" "$out/README.txt"
while read -r file; do cp "$file" "$out/source/"; done < "$fetched"
(cd "$recipe" && tar --uid 0 --gid 0 --exclude .DS_Store -cJf "$out/source/recipe.tar.xz" Dockerfile patches macos)
sed -n 's/^#define FFMPEG_CONFIGURATION "\(.*\)"$/\1/p' "$ff/config.h" > "$out/source/configuration.txt"
test -s "$out/source/configuration.txt"
"$out/bin/ffmpeg" -hide_banner -version | head -1
echo "pley-ffmpeg for macOS is in $out"

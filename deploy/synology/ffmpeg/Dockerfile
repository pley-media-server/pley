# syntax=docker/dockerfile:1.7
# pley-ffmpeg for the Synology package for Intel and AMD: the Docker image's
# FFmpeg with every library it needs, the C library included, as DSM's is too
# old for it. Its GPU drivers are Intel's, the only GPUs those models have.
# scripts/build-spk.sh --ffmpeg takes the folder this writes:
#
#   docker build --platform linux/amd64 \
#       --build-context "ffmpeg=docker-image://ghcr.io/pley-media-server/pley-ffmpeg:$(sh deploy/ffmpeg/tag.sh)" \
#       --output dist/synology-ffmpeg deploy/synology/ffmpeg
#
# "ffmpeg" can also be a folder that scripts/pley-ffmpeg.ps1 -Platform linux
# filled. The packages are those the Pley image installs
# (deploy/docker/Dockerfile says why Intel's driver is the non-free one).

FROM debian:trixie-slim AS build
COPY --from=ffmpeg /usr/ /usr/
RUN --mount=type=bind,from=ffmpeg,source=/packages,target=/tmp/ffmpeg-packages \
    sed -i 's/^Components: main$/Components: main non-free/' /etc/apt/sources.list.d/debian.sources \
    && apt-get update \
    && apt-get install -y --no-install-recommends \
        $(cat /tmp/ffmpeg-packages) fonts-dejavu-core libvulkan1 mesa-vulkan-drivers \
        intel-media-va-driver-non-free libmfx-gen1.2 \
    && ldconfig
COPY bundle.sh run.sh README.txt /tmp/
RUN sh /tmp/bundle.sh /out

# It runs with nothing of Debian's around it, as on DSM.
FROM scratch AS alone
COPY --from=build /out/ /ffmpeg/
COPY --from=build /out/lib/ld-linux-x86-64.so.2 /ld
RUN ["/ld", "--library-path", "/ffmpeg/lib", "/ffmpeg/libexec/ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc2=d=1", "-c:v", "libx264", "/made.mkv"]
RUN ["/ld", "--library-path", "/ffmpeg/lib", "/ffmpeg/libexec/ffprobe", "-v", "error", "/made.mkv"]

FROM scratch
COPY --from=alone /ffmpeg/ /

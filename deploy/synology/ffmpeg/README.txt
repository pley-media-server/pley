pley-ffmpeg for Synology

FFmpeg with Pley's patches, and the libraries and Intel GPU drivers it runs
with. Pley runs it as a separate program. It is not part of Pley, and keeps its
own license: GPL version 2 or later for FFmpeg as built here, and each library's
own for the others.

doc/ffmpeg             FFmpeg's licenses, release source, patches and
                       configuration
doc/libplacebo         libplacebo's license and source
doc/licenses           the licenses of the libraries and drivers, one file for
                       each Debian package they come from, unchanged
doc/packages.txt       those packages, their versions, and the address of each
                       one's source

How it is built: https://github.com/pley-media-server/pley, in deploy/ffmpeg and
deploy/synology/ffmpeg.

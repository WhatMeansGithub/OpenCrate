# FFmpeg notice

OpenCrate bundles an unmodified, statically linked build of FFmpeg as a
separate program (`ffmpeg`) and runs it as a child process to convert audio
files. OpenCrate does not link against FFmpeg.

- **Program:** FFmpeg 9.0.2, https://ffmpeg.org/
- **Licence:** GNU Lesser General Public License, version 2.1 or later
  (LGPL-2.1+). The build is configured without `--enable-gpl` and without
  `--enable-nonfree`.
- **Built-in libraries:** LAME 3.100 (libmp3lame, LGPL-2.1+), Opus 1.5.2
  (BSD), zlib 1.3.1 (zlib licence).
- **Build:** https://github.com/gunnaringe/ffmpeg-lgpl, release `9.0.2-3`
  (`scripts/fetch-ffmpeg.sh` pins the exact files and SHA-256 hashes).
- **Configuration:** `--disable-debug --disable-doc --disable-ffplay
  --disable-network --disable-autodetect --disable-indevs --enable-indev=lavfi
  --disable-outdevs --enable-zlib --enable-libmp3lame --enable-libopus
  --enable-static --disable-shared` (macOS target 11.0).

## Source code

The complete corresponding source of the build is published with the release:

- FFmpeg 9.0.2: https://github.com/gunnaringe/ffmpeg-lgpl/releases/download/9.0.2-3/ffmpeg-9.0.2.tar.xz
- LAME 3.100: https://github.com/gunnaringe/ffmpeg-lgpl/releases/download/9.0.2-3/lame-3.100.tar.gz
- Opus: https://github.com/gunnaringe/ffmpeg-lgpl/releases/download/9.0.2-3/opus-1.5.2.tar.gz
- zlib: https://github.com/gunnaringe/ffmpeg-lgpl/releases/download/9.0.2-3/zlib-1.3.1.tar.gz
- Licence texts: https://github.com/gunnaringe/ffmpeg-lgpl/releases/download/9.0.2-3/LICENSES.txt

You may replace the bundled `ffmpeg` with your own build of the same
sources: it sits next to the OpenCrate program inside the application, and
OpenCrate runs whatever program is there (or the one named by the
`KRATE_FFMPEG` environment variable). On request, the OpenCrate maintainers
will also provide the source.

FFmpeg is a trademark of Fabrice Bellard, originator of the FFmpeg project.

Mirror of all of the above (binaries, sources, checksums): https://github.com/WhatMeansGithub/OpenCrate-releases/releases/tag/ffmpeg-9.0.2-3

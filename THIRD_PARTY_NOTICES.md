# Third-party notices

## FFmpeg

Glint release installers bundle an unmodified FFmpeg executable as a separate
program. FFmpeg is licensed under the GNU LGPL v2.1 or later, and builds that
include GPL components (such as x264 and x265) are licensed under the GNU GPL
v3. The default Windows build fetched by `scripts/fetch-ffmpeg.ps1` comes from
https://www.gyan.dev/ffmpeg/builds/ and is a GPL build.

- Project: https://ffmpeg.org
- Source code: https://github.com/FFmpeg/FFmpeg
- Windows builds and matching source information: https://www.gyan.dev/ffmpeg/builds/
- License text: https://www.ffmpeg.org/legal.html

FFmpeg is a trademark of Fabrice Bellard, originator of the FFmpeg project.
Glint's own source code is licensed under the MIT License (see `LICENSE`).

## Fonts

- **Manrope** — Copyright 2018 The Manrope Project Authors, SIL Open Font License 1.1.
- **JetBrains Mono** — Copyright 2020 The JetBrains Mono Project Authors, SIL Open Font License 1.1.

Font files are self-hosted in `ui/assets/fonts/`.

## Tauri

The desktop shell uses Tauri and its official plugins (MIT / Apache-2.0).
See `src-tauri/Cargo.lock` for the full dependency list.

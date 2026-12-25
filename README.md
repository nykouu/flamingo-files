<div align="center">

<img src="data/icons/app/io.github.nykouu.FlamingoFiles.svg" width="128" alt="Flamingo Files icon">

# Flamingo Files

**The file manager of the [Flamingo](https://github.com/nykouu/flamingo) desktop.**<br>
A fork of [Tuck](https://github.com/anuzdhk/tuck-filemanager) by anuzdhk, reshaped to look and feel like GNOME Files (Nautilus).

[Install](#install) · [Features](#features) · [Build](#build-from-source) · [Shortcuts](#keyboard-shortcuts) · [Developing](#developing) · [Credits](#credits-and-license)

</div>

---

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/nykouu/flamingo-files/main/get.sh | sh
```

It picks the package for your system (Arch, Debian 13+ and Ubuntu 25.04+,
Fedora 43+ or openSUSE Tumbleweed), checks it against the release's
checksums and installs it with your package manager. Anywhere else (Ubuntu
24.04, older systems) it installs the AppImage just for you. Add
`--dry-run` (as `… | sh -s -- --dry-run`) to see what it would do, or
`--flatpak` / `--appimage` to take one of those anyway. Every package is
also on the [releases page](https://github.com/nykouu/flamingo-files/releases).

---

## What's different from Tuck

Flamingo Files keeps Tuck's features and changes how it looks and fits in:

- **Your desktop's style:** colours, accent colour and icons all come from the desktop. Flamingo's Settings choose them, so there are no theme, accent or icon options of its own.
- **A Nautilus-style layout:** the sidebar's header has Search, "Files" and the main menu, as in GNOME Files. The rest of the window is being reworked the same way.
- **Every tool built in:** Convert Images, Convert Video, Convert Audio and the 3D model viewer are always there when the program they use is installed. There's no Addons page to turn them on.
- **Its own name and settings:** the app is `flamingo-files` (`io.github.nykouu.FlamingoFiles`), with its settings in `~/.config/flamingo-files`. On first start it copies Tuck's settings and session, so a Tuck that's still installed keeps its own.

---

## Features

**Browse your way**
- Icons, compact, details and **column** views (Ctrl+4), tabs, and split view (F3)
- A folder tree (F7), a built-in terminal that follows you (F4; drop files on it to type their paths), and an Information panel (F11). It shows a photo's camera, lens, exposure, focal length, flash, when it was taken and where (with a link to the map), a song's title, artist, album, track, year, genre, label, BPM, key, ReplayGain, length and format (with its cover art, from the file or its folder's cover.jpg, in the preview and Quick Look), a video's title, length, bitrate, bit depth, HDR (HDR10, HDR10+, HLG, Dolby Vision), its sound and subtitle tracks with their languages, and its chapters, and a PDF's title, author, pages, page size, dates, the app that made it and what it keeps back (a password, printing, copying). It shows a torrent's name, size, files, trackers, info hash and its magnet link; a layered picture's (PSD, PSB, GIMP's XCF, Krita, OpenRaster) size, colour mode and layers; subtitles' (SRT, WebVTT, ASS/SSA, MicroDVD) format, lines, length, language and encoding; an office file's (Word, Excel, PowerPoint, OpenDocument) title, author, dates, pages, words, sheets, slides and macros; and an e-book's or comic's (EPUB, MOBI, AZW3, FB2, CBZ, CBR, CB7) title, author, series, publisher, language and pages, with its cover as the thumbnail. It also reads games: the title, ID, publisher, region and hardware of ROMs and disc images, from the NES to the Xbox 360, and the icon a game shows in its console's menu (DS, 3DS, GameCube, also from Dolphin's RVZ and WIA, PSP, PS3, PS4, Vita, Xbox 360, Switch homebrew) as its thumbnail. It also reads video game music: for PSF, MiniPSF, PSF2, SSF, GSF, 2SF, SPC, NDS sound data, PS2 sound files and GBA and DS ROMs, the Music section shows the title, game, artist, year, length and who ripped it, and, through [VGMTrans](https://github.com/vgmtrans/vgmtrans), the sound driver and the sequences, instruments, samples and songs inside. SNES (SPC), NES (NSF), Game Boy (GBS), Mega Drive (VGM, GYM), PC Engine (HES), MSX (KSS), Atari (SAP) and ZX Spectrum (AY) music plays in Quick Look and the Information panel, through GStreamer's game music decoder (gst-plugins-bad), and so does Game Boy Advance music (GSF and MiniGSF), played by mGBA. Tracker music (MOD, XM, IT, S3M…) and MIDI play too (MIDI needs a SoundFont, such as `soundfont-fluid`); game music files get the music icon and their real type, wherever the system's guess by name says otherwise
- Live updates, type-ahead, a filter bar, selection mode, per-folder view settings, and session restore

**Find things fast**
- Instant search across your home folder, including inside documents and code (Ctrl+F)
- Filters for kind, date and size, or type them: `kind:pdf`, `modified:week`, `size:>10mb`, `tag:work`

**Preview without opening**
- Press **Space** for Quick Look: images, video, audio, PDFs and comics (CBZ, CBR, CB7) page by page, all their pages, drawn as you scroll, e-books' text (EPUB, Kindle MOBI and AZW3, FictionBook) with their headings and pictures, code with syntax colours, Markdown, archive contents and 3D models
- Arrow keys move to the next file while the preview stays open

**Archives and apps**
- Double-click a `.zip`, `.tar.gz`, `.7z`, `.rar`… to extract it safely next to itself; password-protected archives too
- Right-click › Add to Archive to make ZIP, tar or 7z archives, with optional encryption
- Double-click a `.deb`, `.rpm`, `.flatpakref` or AppImage to install it (an AppImage can also just be opened from there, or after it is installed)

**Organise**
- Tags, star ratings and comments, shared with Dolphin; find everything with a tag from the sidebar
- Git status dots on changed files
- Undo and redo for every file operation; nothing is ever deleted by an undo
- Bookmarks, network shares (SFTP, SMB, FTP, WebDAV), mounting and ejecting drives
- **In the desktop's search:** your files show up in GNOME's (and Flamingo's) overview search, from Flamingo Files' own index; "more results" opens its search. Turn it off in the desktop's Search settings
- **Cleaner:** free space by clearing caches that are safe to delete; it never touches your files
- How full each drive is, in the sidebar
- Properties for drives and servers (right-click one in the sidebar): where it is mounted, its device, UUID, file system and free space, and a symbol or picture of your choice in place of its icon, kept by the drive's UUID so it follows the drive to another port
- Format a drive from its menu (ext4, Btrfs, F2FS, XFS, exFAT, NTFS, FAT32, whichever your system can make; never the one the system runs from), with Case-Insensitive Folders for ext4 and F2FS; a folder on such a drive can then be made case-insensitive in its Properties (only while it is empty)

**Built-in tools** (each appears when the program it uses is installed)
- **Convert Images:** right-click images, or a folder, › Convert Images to WebP, AVIF, JPEG XL, HEIC, JPEG, PNG, TIFF, GIF, BMP or an icon (ICO). Reads those and more: GIF and animated WebP (kept animated as GIF or WebP, else their first frame), PSD, TGA, SVG, camera RAW (DNG, CR2, CR3, NEF, ARW, RAF and others) and more. Uses ImageMagick (HEIC, SVG and RAW need its libheif, librsvg and LibRaw support), or FFmpeg when that is what is installed or ImageMagick can't write a format (no HEIC or ICO then).
- **Convert Video:** right-click › Convert Video to MP4, MKV, WebM, MOV, AVI, MPEG-TS, Ogg, GIF, animated WebP or animated PNG. Codecs: H.264, H.265, VP9, AV1, MPEG-4 (Xvid) or Theora, and ProRes 422 or DNxHR for editing (DaVinci Resolve on Linux reads DNxHR). Simple quality and size presets. Reads most video FFmpeg knows (VOB, MXF, RMVB, DV, GIF…). Uses FFmpeg.
- **Convert Audio:** right-click music, or a folder of it, › Convert Audio to MP3, M4A (AAC or Apple Lossless), FLAC, Opus, Ogg Vorbis, WAV, AIFF, WavPack, WMA or AC-3, keeping tags and cover art where the format holds them. Reads those and DTS, E-AC-3, AMR, CAF, M4B, TTA, Musepack, DSD and more. Uses FFmpeg.
- **3D models:** thumbnails and Quick Look for GLB, glTF, OBJ, STL, 3MF, AMF, PLY, OFF, 3DS, COLLADA (.dae), FBX (binary and text), X3D, VRML, USDA/USDZ and Blender (.blend) files, read without Blender, with their colours where the file has them (binary .usdc isn't read yet) (a .blend file's thumbnail is the preview Blender saved in it). Nothing to install.

Every keyboard shortcut can be changed, and Dolphin's service menus work too.

---

## Build from source

You need Rust (stable) and the development files for GTK 4.16+ and libadwaita 1.6+.

<details>
<summary><b>Arch</b></summary>

```bash
sudo pacman -S base-devel gtk4 libadwaita gtksourceview5 poppler-glib libarchive vte4 gstreamer
```
</details>

<details>
<summary><b>Fedora</b></summary>

```bash
sudo dnf install gcc pkgconf-pkg-config gtk4-devel libadwaita-devel gtksourceview5-devel poppler-glib-devel libarchive-devel vte291-gtk4-devel gstreamer1-devel
```
</details>

<details>
<summary><b>Debian / Ubuntu</b></summary>

```bash
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev libgtksourceview-5-dev libpoppler-glib-dev libarchive-dev libvte-2.91-gtk4-dev libgstreamer1.0-dev gstreamer1.0-plugins-good
```
</details>

For the Music section's details (VGMTrans, built by `packaging/vgminfo.sh`) you also need `cmake` (3.25 or newer), a C++20 compiler and `git`; `./install.sh` builds and installs it when they are there, and without it the section shows tags only.

Then build, run, and install:

```bash
git clone https://github.com/nykouu/flamingo-files.git && cd flamingo-files
cargo build --release
./target/release/flamingo-files  # run it from here, or install it:
./install.sh --user              # just for you, no sudo (sudo ./install.sh for everyone)
./install.sh --user --uninstall  # remove it again
```

How each package is built and how releases are made: [packaging/README.md](packaging/README.md).

---

## Keyboard shortcuts

| Action | Keys |
|---|---|
| Quick Look | <kbd>Space</kbd> |
| Search | <kbd>Ctrl</kbd>+<kbd>F</kbd> |
| New tab / close tab / reopen closed tab | <kbd>Ctrl</kbd>+<kbd>T</kbd> / <kbd>Ctrl</kbd>+<kbd>W</kbd> / <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>T</kbd> |
| Icons / Compact / Details / Columns | <kbd>Ctrl</kbd>+<kbd>1</kbd> … <kbd>Ctrl</kbd>+<kbd>4</kbd> |
| Split view | <kbd>F3</kbd> |
| Terminal / folder tree / information panel | <kbd>F4</kbd> / <kbd>F7</kbd> / <kbd>F11</kbd> |
| Show the sidebar | <kbd>F9</kbd> |
| Go to a location | <kbd>Ctrl</kbd>+<kbd>L</kbd> |
| Rename | <kbd>F2</kbd> |
| Move to Trash / delete permanently | <kbd>Delete</kbd> / <kbd>Shift</kbd>+<kbd>Delete</kbd> |
| Undo / redo | <kbd>Ctrl</kbd>+<kbd>Z</kbd> / <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Z</kbd> |
| Show hidden files | <kbd>Ctrl</kbd>+<kbd>H</kbd> |
| Add folder to Places | <kbd>Ctrl</kbd>+<kbd>B</kbd> |
| Preferences | <kbd>Ctrl</kbd>+<kbd>,</kbd> |
| All shortcuts | <kbd>Ctrl</kbd>+<kbd>/</kbd> or <kbd>Ctrl</kbd>+<kbd>?</kbd> |

Change any of them in **Preferences › Keyboard**.

---

## Developing

```bash
dev/run.sh [FOLDER]                  # build (the quick debug build) and open it
dev/look.sh OUT.png [ACTIONS] [DIR]  # build, open it off-screen, save a picture of the window
dev/pick.sh [open|save|folder] [DIR] # ask it for a file as an app does (the file picker)
```

`dev/run.sh` opens its own window even when an installed Flamingo Files or Tuck is open. `dev/look.sh` runs the app in a screenless pleamar-wm when there is one (else on your display), with its session and caches in a scratch folder. ACTIONS are the test steps below, e.g. `"win.view-mode::details;app.preferences"`. `dev/pick.sh` calls this build's file picker directly (test formats and options included) and prints its answer; with `DIR OUT.png [ACTIONS]` after the mode it saves a picture instead.

<details>
<summary><b>Project layout</b></summary>

- `crates/tuck-core`: UI-free logic (files, archives, search, updates, …) with its own tests
- `crates/tuck`: the GTK 4 / libadwaita app (the `flamingo-files` package)
- `data/`: desktop entry, AppStream metadata, icons and the portal files (file picker and Open With)
- `packaging/`: `.deb`, RPM, AppImage and Arch packaging, version scripts
- `docs/`: Tuck's [Dolphin parity checklist](docs/PARITY.md), [plan](docs/PLAN.md) and [benchmarks](docs/BENCHMARKS.md)

The crates and CSS classes keep Tuck's names inside the code.

Tests: `cargo test --workspace`. Lints: `cargo clippy --workspace --all-targets -- -D warnings`.
</details>

<details>
<summary><b>Translations</b></summary>

Texts are written in English in the code and looked up in the user's language when shown: `t("…")` for a fixed text, `tr!("… {} …", a)` for one with values (a translation may reorder them with `{0}`, `{1}`), `tn("1 file", "{} files", n)` for a count, and `n_!("…")` to mark a text in a table that is translated where it is shown. The catalogues are `po/LANG.po`, built into the program (`crates/tuck-core/src/i18n.rs`); the language comes from `LANGUAGE`, `LC_ALL`, `LC_MESSAGES` or `LANG`.

```bash
python3 tools/i18n.py pot     # collect the texts into po/flamingo-files.pot
python3 tools/i18n.py merge   # bring every po/LANG.po up to date with it
python3 tools/i18n.py check   # msgfmt's statistics for each language
LANGUAGE=de dev/run.sh        # try a language
```
</details>

<details>
<summary><b>Scripting and test hooks</b></summary>

```bash
TUCK_ACTIONS="win.view-mode::details;win.split" TUCK_SCREENSHOT=/tmp/shot.png ./target/release/flamingo-files ~/
```

`TUCK_ACTIONS` runs window and app actions in order (see `crates/tuck/src/debug.rs` for the other steps). `TUCK_SCREENSHOT` renders the window to PNG and then closes it. Scripted runs start their own instance. `TUCK_DEBUG_TIMING=1` prints listing timings; `TUCK_DEBUG_KEYS=1` logs keyboard focus.
</details>

---

## Credits and license

Flamingo Files is free software under the **GPL-3.0-or-later** licence (see [LICENSE](LICENSE)), maintained by nykouu.

- It is a fork of [Tuck](https://github.com/anuzdhk/tuck-filemanager) by anuzdhk (GPL-3.0-or-later); nearly all of the code is Tuck's. If you like it, consider [supporting Tuck's author](https://ko-fi.com/anujdhakal).
- App installation is ported from [Teku](https://github.com/anuzdhk/teku) by anuzdhk (GPL-3.0-or-later). See `crates/tuck-core/src/install/`.
- UI icons: [Tabler Icons](https://github.com/tabler/tabler-icons) (MIT, `LICENSES/tabler-icons-MIT.txt`) and [Material Symbols](https://github.com/google/material-design-icons) (Apache-2.0, `LICENSES/material-symbols-Apache-2.0.txt`). The app icon and the folder and document icons are Tuck's original artwork. See `data/icons/README.md`.
- Phone names: [Google Play's list of supported devices](https://support.google.com/googleplay/answer/1727131) (`crates/tuck-core/data/supported-devices.tsv.gz`, refreshed with `dev/supported-devices.py`), used to show a connected phone by the name it is sold under.
- Game Boy Advance music (GSF) plays in Quick Look through [mGBA](https://mgba.io) (MPL-2.0) and [psflib](https://github.com/kode54/psflib) (MIT), built into `flamingo-vgmplay` (`vgminfo/vgmplay.cpp`, which drives mGBA as [ZXTune](https://github.com/vitamin-caig/zxtune)'s GSF player does); their licences, and those of the parts of mGBA it uses (blip_buf, inih), are in `LICENSES/vgmplay.txt`.
- Photo details (EXIF) are read with [kamadak-exif](https://github.com/kamadak/exif-rs) (BSD-2-Clause).
- The Music section's details come from [VGMTrans](https://github.com/vgmtrans/vgmtrans) (zlib), built into `flamingo-vgminfo` (`vgminfo/`, at the commit `vgminfo/vgmtrans.pin` names) with the libraries it bundles (fmt, spdlog, zlib, minizip, libchdr, unarr, mio, nlohmann/json); their licences are in `LICENSES/vgmtrans.txt`.
- `crates/tuck-core/tests/fixtures/tree.rar` comes from the compress-tools crate (MIT OR Apache-2.0).
- The Information panel's game details (`crates/tuck-core/src/rom/`) follow [rom-properties](https://github.com/GerbilSoft/rom-properties) by David Korth (GPL-2.0-or-later): its sources are the reference for the formats, and the tables in `rom/data/` (publishers, NES mappers) are its own. Compressed disc images (CHD) are read with [chd-rs](https://github.com/SnowflakePowered/chd-rs) (BSD-3-Clause).
- Translations (German, Spanish, French and Brazilian Portuguese, in `po/`): where a text is worded as in GNOME, its translation is taken from the translations of [Nautilus](https://gitlab.gnome.org/GNOME/nautilus) (GPL-3.0-or-later), [GTK](https://gitlab.gnome.org/GNOME/gtk) and [libadwaita](https://gitlab.gnome.org/GNOME/libadwaita) (LGPL-2.1-or-later), by the GNOME translation teams; the rest were written for Flamingo Files.
- RAR extraction uses the system libarchive (BSD-2-Clause). Password-protected RAR uses the system `unrar` if present; it isn't bundled.

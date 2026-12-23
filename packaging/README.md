# Packaging Flamingo Files

Flamingo Files needs **GTK ≥ 4.16** and **libadwaita ≥ 1.6** at run time. Every
system the Flamingo desktop supports gets a package:

| System | Package | Built on, tested on |
|---|---|---|
| Arch Linux and derivatives | `.pkg.tar.zst` | Arch; Arch |
| Debian 13+, Ubuntu 25.04+ (and derivatives) | `.deb` | Debian 13; Debian 13 and the newest Ubuntu |
| Fedora 43+ | `.fc43.rpm` | Fedora 43; Fedora 43 and the newest Fedora |
| openSUSE Tumbleweed | `.suse.rpm` | Tumbleweed; Tumbleweed |
| Ubuntu 24.04 and anything else with Flatpak | `.flatpak` (x86_64, and aarch64 while the repository is public) | GNOME 50 runtime |
| Anything else with glibc | AppImage | Arch; starts on Ubuntu 22.04 |

All native packages install the same files: `/usr/bin/flamingo-files`, the desktop entry
(`io.github.nykouu.FlamingoFiles.desktop`, which also registers Flamingo Files for folders),
AppStream metadata, the app icon (SVG and 16–512 px PNG), licences and README.

Flamingo Store's `packaging/` is laid out the same way, with the same
scripts and the same workflow jobs, so a change to one is easy to copy to
the other.

## What every package depends on

Flamingo Files links to GTK, libadwaita, GtkSourceView, VTE, Poppler and
libarchive. These it only reaches while running, so nothing complains when
they are missing: each package names them itself (their names on each system
are in the PKGBUILD, the spec and `crates/tuck/Cargo.toml`).

| What | For |
|---|---|
| GVfs with its SMB, NFS and MTP parts and its FUSE mount, UDisks | Trash, drives, network folders, phones |
| GStreamer's base and good plugins (on Debian also GTK's GStreamer player) | video and audio in Quick Look |
| GStreamer's libav plugin, FFmpeg, ffmpegthumbnailer | H.264 and AAC, Compress Video and Convert Audio, video thumbnails. Recommended, not required, on Fedora and openSUSE, whose repositories leave some codecs out |
| librsvg, shared-mime-info, desktop-file-utils, xdg-utils | SVG pictures, file types, installing AppImages, default apps |

`packaging/ci/install-test.sh` checks that they came with the package.

## Releasing

```bash
packaging/bump-version.sh 0.3.0 "One-line summary"
git commit -am "Release 0.3.0" && git tag v0.3.0 && git push && git push origin v0.3.0
```

`bump-version.sh` writes the version into `Cargo.toml`/`Cargo.lock`, the RPM
spec (with a changelog entry), the PKGBUILD and the AppStream release list.
Pushing the tag runs `.github/workflows/release.yml`: it checks the versions
agree, runs `packages.yml` (every package, each built in a container of its
system, then each installed on a fresh copy of the oldest and newest system
it is for and run), writes `SHA256SUMS`, and publishes a GitHub release with
all of them.

To try a packaging change without releasing, run **Packages** from the
Actions tab, or push a change under `packaging/`: the packages are then left
on the run's page.

## Building one package by hand

Each format has a `build.sh` that takes `deps` (install what the build needs,
as root, on that system) or an output folder:

```bash
packaging/arch/build.sh deps && packaging/arch/build.sh out    # Arch
packaging/deb/build.sh deps && packaging/deb/build.sh out      # Debian, Ubuntu
packaging/rpm/build.sh deps && packaging/rpm/build.sh out      # Fedora, openSUSE
flatpak-builder --user --install-deps-from=flathub --force-clean build-flatpak \
    packaging/flatpak/io.github.nykouu.FlamingoFiles.json      # Flatpak
packaging/ci/install-test.sh out flamingo-files                # install it here and run it (root)
```

## Each format

### The video game music helpers: `packaging/vgminfo.sh`

Every package also builds the helpers in `vgminfo/` and installs them in
`PREFIX/libexec/flamingo-files/`: `flamingo-vgminfo` (VGMTrans's core, for
the Info panel's Music section) and `flamingo-vgmplay` (mGBA and psflib,
playing GSF music for Quick Look). Their sources are fetched at the commits
`vgminfo/vgmtrans.pin`, `mgba.pin` and `psflib.pin` name. They need cmake
3.25+, a C++20 compiler and git, and take a few minutes. The Arch, Debian,
Flatpak and AppImage builds fetch them over the network; the RPM, built
offline, gets them from a third tarball (`make-sources.sh` writes it with
`packaging/vgminfo.sh source DIR`). To move a pin, put the new commit in its
file and check the Music section and Quick Look on a few PSF, SPC, GSF and
NDS files.

### From source: `install.sh`

```bash
./install.sh --user            # just you, in ~/.local (no sudo)
sudo ./install.sh              # everyone, in /usr/local
./install.sh --user --set-default   # also open folders with Flamingo Files
./install.sh --user --uninstall
```

`--destdir DIR --prefix /usr --no-build` stages an install for packagers.
Every installed file is listed in `share/tuck/install-manifest`, and
`--uninstall` removes exactly those. Outside `/usr`, the menu entry gets the
full path to the binary, so the app is found even if `~/.local/bin` isn't on
`PATH`.

Tested: staged install and uninstall, and a real `--user` install with
`--set-default` into a fresh home folder (GIO then reports Flamingo Files as the
default for `inode/directory`).

### Debian / Ubuntu: `cargo deb -p flamingo-files`

Configured in `crates/tuck/Cargo.toml` (`[package.metadata.deb]`). Library
dependencies are worked out from the binary, plus explicit minimums for GTK
and libadwaita, and what it uses without linking to (below).

Tested: built here, contents and control fields inspected, the extracted
binary runs, the bundled desktop and AppStream files validate, and
`apt-get install -s` resolves every dependency on Ubuntu 26.04.

### Flatpak: `packaging/flatpak/io.github.nykouu.FlamingoFiles.json`

GNOME 50 runtime, with poppler and VTE built in (the runtime has neither),
and the crates fetched during the build (`--share=network`, allowed outside
Flathub; Flathub would need a generated `cargo-sources.json`). The sandbox
can see every file (`--filesystem=host`), talks to GVfs and UDisks, and may
start programs outside it through `flatpak-spawn --host`
(`org.freedesktop.Flatpak`).

**Not yet made sandbox-aware:** Flamingo Files starts other programs (Open
With, the terminal's shell, installers, `git`, `ffmpeg`…) as if it were not in
a sandbox, so inside the Flatpak those only find what the GNOME runtime has.
Until they go through `flatpak-spawn --host` when `/.flatpak-info` exists,
the native packages are the full app.

### Fedora / openSUSE: `packaging/rpm/flamingo-files.spec`

```bash
packaging/rpm/make-sources.sh ~/rpmbuild/SOURCES   # source + vendored crates
rpmbuild -ba packaging/rpm/flamingo-files.spec
```

Builds offline from the vendored crates, so it also works in mock, COPR and
OBS. BuildRequires use `pkgconfig(...)` names, which both Fedora and openSUSE
provide.

`packaging/rpm/build.sh` does both steps and builds the binary packages
only. Fedora's are built on Fedora 43, the oldest Fedora still supported, so
they install on 43 and newer; openSUSE's on Tumbleweed, named `….suse.….rpm`
(openSUSE has no `%dist`).

### AppImage: `packaging/appimage/build.sh`

Uses quick-sharun from pkgforge-dev's Anylinux-AppImages (pinned revision) in an
Arch Linux container. It bundles every library, glibc and its loader included,
so the AppImage doesn't depend on the host's C library and runs on older
distributions too. `packages.yml` builds it and checks that it starts on
Ubuntu 22.04, the system the AppImage catalog tests on.

GStreamer plugins aren't bundled, so video and audio previews in Quick Look use
the host's GStreamer if present.

### Arch: `packaging/arch/PKGBUILD`

`makepkg -si` in `packaging/arch/`. Builds from the release tag's source
tarball, runs the core tests, and installs with `install.sh`. For the AUR,
replace `sha256sums=('SKIP')` with the tarball's real checksum.

`packaging/arch/build.sh` builds it from the checkout instead of the tag
(as the user `builder` when run as root, since makepkg refuses root).

## Default file manager

The desktop entry declares `inode/directory` and the archive types it opens
(ZIP, 7-Zip, tar and its compressed kinds, RAR). To make Flamingo Files *the*
default: **Preferences › General › Default File Manager › Make Default** (uses GIO, the same as
`xdg-mime default io.github.nykouu.FlamingoFiles.desktop inode/directory application/zip`), or
`install.sh --set-default`. ZIP files are also claimed at start when no app opens them yet;
an archive handed over opens as a folder (or is extracted, with Extract Opened Archives).

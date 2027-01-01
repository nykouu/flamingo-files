# SPDX-License-Identifier: GPL-3.0-or-later
# Fedora and openSUSE. Builds offline from the source tarball plus a
# vendored-crates tarball; packaging/rpm/make-sources.sh creates both.
Name:           flamingo-files
Version:        0.2.19
Release:        1%{?dist}
Summary:        Fast, friendly file manager
# Flamingo Files is GPL-3.0-or-later; bundled icons are MIT (Tabler) and Apache-2.0
# (Material Symbols); vendored Rust crates are MIT/Apache-2.0/BSD/Zlib/Unicode.
License:        GPL-3.0-or-later AND MIT AND Apache-2.0 AND Zlib AND BSD-3-Clause AND LGPL-3.0-only AND LGPL-2.1-only AND MPL-2.0
URL:            https://github.com/nykouu/flamingo-files
Source0:        %{name}-%{version}.tar.gz
Source1:        %{name}-%{version}-vendor.tar.xz
# VGMTrans (zlib) and the libraries it bundles, mGBA (MPL-2.0) and psflib
# (MIT), for flamingo-vgminfo and flamingo-vgmplay
Source2:        %{name}-%{version}-vgm.tar.xz

BuildRequires:  cargo >= 1.88
BuildRequires:  rust >= 1.88
BuildRequires:  gcc
BuildRequires:  gcc-c++
BuildRequires:  cmake >= 3.25
BuildRequires:  pkgconfig(gtk4) >= 4.16
BuildRequires:  pkgconfig(libadwaita-1) >= 1.6
BuildRequires:  pkgconfig(gtksourceview-5)
BuildRequires:  pkgconfig(poppler-glib)
BuildRequires:  pkgconfig(libarchive)
BuildRequires:  pkgconfig(vte-2.91-gtk4)
# (the gstreamer crate: Hardware Acceleration sets the video decoders' ranks)
BuildRequires:  pkgconfig(gstreamer-1.0)
BuildRequires:  desktop-file-utils

Requires:       hicolor-icon-theme
Requires:       shared-mime-info
Requires:       desktop-file-utils
Requires:       xdg-utils
# Trash, drives, network folders and phones
Requires:       gvfs
Requires:       gvfs-fuse
Requires:       udisks2
# Video and audio in Quick Look
%if 0%{?suse_version}
Requires:       gvfs-backends
Requires:       gvfs-backend-samba
Requires:       gstreamer-plugins-base
Requires:       gstreamer-plugins-good
Recommends:     gstreamer-plugins-libav
Recommends:     ffmpeg
%else
Requires:       gvfs-smb
Requires:       gvfs-nfs
Requires:       gvfs-mtp
Requires:       gstreamer1-plugins-base
Requires:       gstreamer1-plugins-good
Recommends:     gstreamer1-plugin-libav
# (ffmpeg-free, or RPM Fusion's ffmpeg)
Recommends:     /usr/bin/ffmpeg
%endif
# Video thumbnails. This and the two above are only recommended, as the
# codecs are left out of some of these systems' repositories: they are
# installed by default where there are any.
Recommends:     ffmpegthumbnailer
# SNES, NES and other game music in Quick Look (GStreamer's gme)
%if 0%{?suse_version}
Recommends:     gstreamer-plugins-bad
%else
Recommends:     gstreamer1-plugins-bad-free-extras
# MIDI: GStreamer's FluidSynth and a SoundFont
Recommends:     gstreamer1-plugins-bad-free-fluidsynth
Recommends:     fluid-soundfont-gm
%endif
Recommends:     git
Suggests:       flatpak
Suggests:       ImageMagick

%description
Flamingo Files is a fast, friendly file manager: icons, compact and details views,
tabs and split view, Quick Look previews with Space, instant search, safe
double-click archive extraction, built-in app installation, tags and
service menus shared with Dolphin, git status and a built-in terminal.

%prep
%autosetup -n %{name}-%{version}
# (the vendored crates and the VGM sources by hand: with `-a 1 -a 2` the
# rpm the builds use unpacked only the last, and the crates never arrived)
tar -xJf %{SOURCE1}
tar -xJf %{SOURCE2}
mkdir -p .cargo
cat > .cargo/config.toml <<'CFG'
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "vendor"
CFG

%build
export RUSTFLAGS="%{?build_rustflags}"
cargo build --release --locked --offline -p flamingo-files
VGM_SOURCES=vgmsrc sh packaging/vgminfo.sh

%install
./install.sh --no-build --prefix %{_prefix} --destdir %{buildroot}
# Licences and docs are installed by %%license / %%doc below.
rm -rf %{buildroot}%{_datadir}/licenses/flamingo-files %{buildroot}%{_datadir}/doc/flamingo-files %{buildroot}%{_datadir}/flamingo-files

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/io.github.nykouu.FlamingoFiles.desktop
%{buildroot}%{_bindir}/flamingo-files --version

%files
%license LICENSE LICENSES/*
%doc README.md
%{_bindir}/flamingo-files
%{_prefix}/libexec/flamingo-files/flamingo-vgminfo
%{_prefix}/libexec/flamingo-files/flamingo-vgmplay
%{_datadir}/applications/io.github.nykouu.FlamingoFiles.desktop
%{_datadir}/metainfo/io.github.nykouu.FlamingoFiles.metainfo.xml
%{_datadir}/xdg-desktop-portal/portals/flamingofiles.portal
%{_datadir}/dbus-1/services/org.freedesktop.impl.portal.desktop.flamingofiles.service
%{_datadir}/dbus-1/services/io.github.nykouu.FlamingoFiles.SearchProvider.service
%{_datadir}/gnome-shell/search-providers/io.github.nykouu.FlamingoFiles.search-provider.ini
%{_datadir}/icons/hicolor/*/apps/io.github.nykouu.FlamingoFiles.*

%changelog
* Fri Jan 01 2027 nykouu <nykouu@users.noreply.github.com> - 0.2.19-1
- Open as Admin for folders, QEMU disk images start in QEMU, and WireGuard configurations open in Flamingo Settings as VPNs

* Mon Dec 28 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.18-1
- The file picker opens in other apps again (0.2.17's could not start); Add to Archive gains a compression level, a folder inside and moving the originals to the Trash; VectorCraft documents show their artwork; covers on MPRIS are square; flamingo-files --thumbnail for Flamingo's desktop icons; lost+found is hidden; names that translations broke (drives, launchers, shortcuts) fixed; build images from whichever registry answers

* Mon Dec 28 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.17-1
- Album folders with their cover, songs and a player; music tags to edit in the info panel; folder icons from folder or cover pictures; info for archives, code and installers; new video and sound controls; bookmarks open in a new tab or window; Back keeps the scroll position; files picked on a network share reach the app that asked; per-folder sort; translations

* Wed Dec 23 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.16-1
- Quick Look shows every page of PDFs and comics and e-books' text; the Information panel reads torrents, layered pictures, subtitles, office files, books, photos, music and video; game music and MIDI play; many more conversion formats

* Mon Dec 21 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.15-1
- Font preview and Install All Fonts, Shorten Names at the End, transfers that skip a bad item instead of a whole folder, Windows applications open or install

* Sun Dec 20 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.14-1
- Builds on Debian, Ubuntu, Fedora and openSUSE again (0.2.13's packages could not be built)

* Sun Dec 20 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.13-1
- Convert Video: containers, codecs, hardware acceleration and Replace Originals; progress on the app's icon; media details in the info panel

* Fri Dec 18 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.12-1
- Format drives, case-insensitive folders, RVZ/WIA banners

* Fri Dec 18 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.11-1
- Friendly drive paths, default apps open directly, Convert Video, Hidden, run in your shell, search provider

* Fri Dec 18 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.10-1
- Open With dialog with Set as default; drives named by their label

* Thu Dec 17 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.9-1
- Drive Properties, Open in the AppImage install dialogs

* Thu Dec 17 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.8-1
- Game details and icons for ROMs, more 3D model formats

* Thu Dec 17 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.7-1
- Unmount moved to a drive's right-click menu; mounted network drives are left out of the sidebar unless turned on in Preferences

* Wed Dec 16 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.6-1
- Servers by their bookmark's name in the address bar; no Claude Code or Ghostty entries in the context menu

* Wed Dec 16 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.5-1
- Show in folder in other apps opens Flamingo Files; Send to Claude is gone from its menus

* Wed Dec 16 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.4-1
- Network folders by their addresses, read-only Windows drives, everything it needs installed with it

* Wed Dec 16 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.3-1
- Paste works in empty folders and from anywhere in the window, copied pictures can be pasted, and the file picker opens for other apps again

* Tue Dec 15 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.2-1
- ZIP files open in Flamingo Files (as folders, or extracted); it lists itself for the archive types it opens

* Mon Dec 14 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.1-1
- Folder symbols and images, folder sizes, default apps

* Mon Dec 14 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.1-1
- Folder symbols and images, folder sizes, default apps

* Sat Dec 12 2026 nykouu <nykouu@users.noreply.github.com> - 0.2.0-1
- First Flamingo Files release: Nautilus's look, archives that open like folders, previews in the information panel, textured 3D models including Blender files, network servers found as Dolphin finds them, and a Nautilus-style file picker

* Sun Nov 08 2026 anuzdhk <95576641+anuzdhk@users.noreply.github.com> - 0.1.5-1
- Pick files with Tuck in other apps, Audio Converter addon, update notifications, drag-and-drop fixes

* Sat Nov 07 2026 anuzdhk <95576641+anuzdhk@users.noreply.github.com> - 0.1.4-1
- Addons (image converter, video compressor, 3D model viewer), compact search results, column drag and drop, and an AppImage that runs on older systems

* Sat Nov 07 2026 anuzdhk <95576641+anuzdhk@users.noreply.github.com> - 0.1.3-1
- Column view, sidebar redesign with drives, AMOLED Black theme, smarter header, in-place AppImage updates

* Fri Nov 06 2026 anuzdhk <95576641+anuzdhk@users.noreply.github.com> - 0.1.2-1
- Cleaner, drive usage in the sidebar, Storage in Preferences, resizable sidebar, Quick Look header fix

* Fri Nov 06 2026 anuzdhk <95576641+anuzdhk@users.noreply.github.com> - 0.1.1-1
- AppImage now follows Tuck's own styling and runs natively on Wayland; one-line curl installer; debug packages no longer published

* Fri Nov 06 2026 anuzdhk <95576641+anuzdhk@users.noreply.github.com> - 0.1.0-1
- First release

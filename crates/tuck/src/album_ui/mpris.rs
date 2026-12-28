// SPDX-License-Identifier: GPL-3.0-or-later
//! MPRIS for the album the information panel plays: the desktop's media
//! controls (Flamingo's, KDE's, the media keys) see what plays, its cover
//! and where it is, and play, pause, skip and seek it. The name
//! (org.mpris.MediaPlayer2.FlamingoFiles.instance<pid>) is owned while an
//! album plays or is paused, and given up when it stops.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use gtk::{gio, glib};

use super::Player;

const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const XML: &str = r#"<node>
<interface name="org.mpris.MediaPlayer2">
  <method name="Raise"/><method name="Quit"/>
  <property name="CanQuit" type="b" access="read"/>
  <property name="CanRaise" type="b" access="read"/>
  <property name="HasTrackList" type="b" access="read"/>
  <property name="Identity" type="s" access="read"/>
  <property name="DesktopEntry" type="s" access="read"/>
  <property name="SupportedUriSchemes" type="as" access="read"/>
  <property name="SupportedMimeTypes" type="as" access="read"/>
</interface>
<interface name="org.mpris.MediaPlayer2.Player">
  <method name="Next"/><method name="Previous"/><method name="Pause"/>
  <method name="PlayPause"/><method name="Stop"/><method name="Play"/>
  <method name="Seek"><arg direction="in" type="x" name="Offset"/></method>
  <method name="SetPosition"><arg direction="in" type="o" name="TrackId"/><arg direction="in" type="x" name="Position"/></method>
  <method name="OpenUri"><arg direction="in" type="s" name="Uri"/></method>
  <signal name="Seeked"><arg type="x" name="Position"/></signal>
  <property name="PlaybackStatus" type="s" access="read"/>
  <property name="LoopStatus" type="s" access="read"/>
  <property name="Rate" type="d" access="read"/>
  <property name="Shuffle" type="b" access="read"/>
  <property name="Metadata" type="a{sv}" access="read"/>
  <property name="Volume" type="d" access="read"/>
  <property name="Position" type="x" access="read"/>
  <property name="MinimumRate" type="d" access="read"/>
  <property name="MaximumRate" type="d" access="read"/>
  <property name="CanGoNext" type="b" access="read"/>
  <property name="CanGoPrevious" type="b" access="read"/>
  <property name="CanPlay" type="b" access="read"/>
  <property name="CanPause" type="b" access="read"/>
  <property name="CanSeek" type="b" access="read"/>
  <property name="CanControl" type="b" access="read"/>
</interface>
</node>"#;

/// The bus connection and the objects registered on it, once the name is owned
type Conn = Rc<RefCell<Option<(gio::DBusConnection, Vec<gio::RegistrationId>)>>>;

/// The name owned, and what was last told (sent again only when changed)
pub(super) struct Mpris {
    owner: gio::OwnerId,
    conn: Conn,
    told: RefCell<Option<(String, String)>>,
}

impl Mpris {
    pub(super) fn new(player: &Rc<Player>) -> Mpris {
        let name = format!("org.mpris.MediaPlayer2.FlamingoFiles.instance{}", std::process::id());
        let conn: Conn = Rc::default();
        let weak = Rc::downgrade(player);
        let slot = conn.clone();
        let owner = gio::bus_own_name(
            gio::BusType::Session,
            &name,
            gio::BusNameOwnerFlags::NONE,
            move |c, _| {
                let ids = register(&c, &weak);
                *slot.borrow_mut() = Some((c, ids));
            },
            |_, _| {},
            |_, _| {},
        );
        Mpris { owner, conn, told: RefCell::new(None) }
    }

    /// Gives the name up, and the objects
    pub(super) fn close(self) {
        if let Some((c, ids)) = self.conn.borrow_mut().take() {
            for id in ids {
                let _ = c.unregister_object(id);
            }
        }
        gio::bus_unown_name(self.owner);
    }

    /// Tells what changed: playing or not, the track
    pub(super) fn changed(&self, player: &Player) {
        let Some(c) = self.conn.borrow().as_ref().map(|(c, _)| c.clone()) else { return };
        let now = (status(player).to_string(), track_id(player));
        if self.told.borrow().as_ref() == Some(&now) {
            return;
        }
        *self.told.borrow_mut() = Some(now);
        let dict = glib::VariantDict::new(None);
        for p in ["PlaybackStatus", "Metadata", "CanGoNext", "CanGoPrevious", "CanSeek"] {
            dict.insert_value(p, &property(player, p));
        }
        let args = glib::Variant::tuple_from_iter([PLAYER.to_variant(), dict.end(), Vec::<String>::new().to_variant()]);
        let _ = c.emit_signal(None, PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged", Some(&args));
    }

    /// Tells that the position jumped
    pub(super) fn seeked(&self, us: i64) {
        if let Some(c) = self.conn.borrow().as_ref().map(|(c, _)| c.clone()) {
            let _ = c.emit_signal(None, PATH, PLAYER, "Seeked", Some(&(us,).to_variant()));
        }
    }
}

fn register(c: &gio::DBusConnection, player: &Weak<Player>) -> Vec<gio::RegistrationId> {
    let node = gio::DBusNodeInfo::for_xml(XML).expect("MPRIS XML");
    let mut ids = Vec::new();
    for iface in [ROOT, PLAYER] {
        let info = node.lookup_interface(iface).expect("interface");
        let (calls, props) = (player.clone(), player.clone());
        let id = c
            .register_object(PATH, &info)
            .method_call(move |_, _, _, _, method, params, invocation| {
                if let Some(p) = calls.upgrade() {
                    call(&p, method, &params);
                }
                invocation.return_value(None);
            })
            .property(move |_, _, _, _, name| match props.upgrade() {
                Some(p) => property(&p, name),
                None => false.to_variant(),
            })
            .build();
        if let Ok(id) = id {
            ids.push(id);
        }
    }
    ids
}

fn call(p: &Rc<Player>, method: &str, params: &glib::Variant) {
    let stream = p.stream.borrow().clone();
    match method {
        "Play" => match stream {
            Some(s) => s.play(),
            None => p.step(0),
        },
        "Pause" => {
            if let Some(s) = stream {
                s.pause();
            }
        }
        "PlayPause" => match stream {
            Some(s) if s.is_playing() => s.pause(),
            Some(s) => s.play(),
            None => p.step(0),
        },
        "Stop" => p.stop(),
        "Next" => p.step(1),
        "Previous" => {
            // (as players do: back to the start first, unless at it)
            match stream {
                Some(s) if s.timestamp() > 3_000_000 => p.seek(0.0),
                _ => p.step(-1),
            }
        }
        "Seek" => {
            let by: i64 = params.child_value(0).get().unwrap_or(0);
            if let Some(s) = stream {
                p.seek((s.timestamp() + by).max(0) as f64 / 1_000_000.0);
            }
        }
        "SetPosition" => {
            let at: i64 = params.child_value(1).get().unwrap_or(0);
            p.seek(at.max(0) as f64 / 1_000_000.0);
        }
        _ => {}
    }
    p.mark();
}

fn status(p: &Player) -> &'static str {
    match p.stream.borrow().as_ref() {
        Some(s) if s.is_playing() => "Playing",
        Some(_) => "Paused",
        None => "Stopped",
    }
}

fn track_id(p: &Player) -> String {
    match p.index.get() {
        Some(i) => format!("/org/flamingo/Files/track/{i}"),
        None => "/org/mpris/MediaPlayer2/TrackList/NoTrack".into(),
    }
}

/// The cover as a file the controls can read (written once per album, in
/// the cache)
fn art_url(p: &Player) -> Option<String> {
    let album = p.album.borrow().clone()?;
    let bytes = album.cover.as_ref()?;
    let hash = glib::compute_checksum_for_data(glib::ChecksumType::Md5, bytes)?;
    let dir = tuck_core::paths::cache_home().join("flamingo-files").join("covers");
    // (a square PNG: the controls draw the art in a square and stretched a
    // cover that is not one, and some read the .img the file was before as
    // nothing they know)
    let file = dir.join(format!("{hash}.png"));
    if !file.exists() {
        std::fs::create_dir_all(&dir).ok()?;
        let img = image::load_from_memory(bytes).ok()?;
        let side = img.width().min(img.height());
        let sq = img.crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side);
        let sq = if side > 512 { sq.resize_exact(512, 512, image::imageops::FilterType::Lanczos3) } else { sq };
        let tmp = file.with_extension(format!("png.{}", std::process::id()));
        sq.save_with_format(&tmp, image::ImageFormat::Png).ok()?;
        std::fs::rename(&tmp, &file).ok()?;
    }
    Some(gio::File::for_path(&file).uri().to_string())
}

fn metadata(p: &Player) -> glib::Variant {
    let dict = glib::VariantDict::new(None);
    let id = glib::variant::ObjectPath::try_from(track_id(p)).expect("object path");
    dict.insert_value("mpris:trackid", &id.to_variant());
    let album = p.album.borrow().clone();
    if let (Some(a), Some(i)) = (album, p.index.get())
        && let Some(t) = a.tracks.get(i)
    {
        dict.insert_value("xesam:title", &t.title.to_variant());
        dict.insert_value("xesam:album", &a.title.to_variant());
        let artist = t.artist.clone().or_else(|| a.artist.clone());
        if let Some(artist) = artist {
            dict.insert_value("xesam:artist", &vec![artist].to_variant());
        }
        if let Some(artist) = &a.artist {
            dict.insert_value("xesam:albumArtist", &vec![artist.clone()].to_variant());
        }
        if let Some(n) = t.number {
            dict.insert_value("xesam:trackNumber", &(n as i32).to_variant());
        }
        if let Some(n) = t.disc {
            dict.insert_value("xesam:discNumber", &(n as i32).to_variant());
        }
        let length = p.stream.borrow().as_ref().map(|s| s.duration()).filter(|d| *d > 0).unwrap_or(t.duration.as_micros() as i64);
        dict.insert_value("mpris:length", &length.to_variant());
        dict.insert_value("xesam:url", &gio::File::for_path(&t.path).uri().to_variant());
        if let Some(url) = art_url(p) {
            dict.insert_value("mpris:artUrl", &url.to_variant());
        }
    }
    dict.end()
}

fn property(p: &Player, name: &str) -> glib::Variant {
    let n = p.album.borrow().as_ref().map(|a| a.tracks.len()).unwrap_or(0);
    let i = p.index.get();
    match name {
        "CanQuit" | "CanRaise" | "HasTrackList" | "Shuffle" => false.to_variant(),
        "Identity" => "Flamingo Files".to_variant(),
        "DesktopEntry" => crate::APP_ID.to_variant(),
        "SupportedUriSchemes" | "SupportedMimeTypes" => Vec::<String>::new().to_variant(),
        "PlaybackStatus" => status(p).to_variant(),
        "LoopStatus" => "None".to_variant(),
        "Rate" | "MinimumRate" | "MaximumRate" => 1.0f64.to_variant(),
        "Volume" => p.volume().to_variant(),
        "Metadata" => metadata(p),
        "Position" => p.stream.borrow().as_ref().map(|s| s.timestamp()).unwrap_or(0).to_variant(),
        "CanGoNext" => i.is_some_and(|i| i + 1 < n).to_variant(),
        "CanGoPrevious" => i.is_some().to_variant(),
        "CanPlay" | "CanPause" | "CanControl" => true.to_variant(),
        "CanSeek" => p.stream.borrow().as_ref().is_some_and(|s| s.is_seekable()).to_variant(),
        _ => false.to_variant(),
    }
}

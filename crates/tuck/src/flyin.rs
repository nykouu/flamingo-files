// SPDX-License-Identifier: GPL-3.0-or-later
//! A transfer setting off: its files' icons (a stack of up to three for
//! several) come up in the middle of the window, then shrink along an arc
//! that dips under them into the File Operations button in the header bar,
//! shown from the start, which bounces as they land (style.css .job-landed). Drawn on a layer over the whole window that
//! takes no input; with animations off (Settings, gtk-enable-animations)
//! nothing flies and the button just shows.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib, graphene, gsk};

/// The icons' size as they come up, and as they land (the spinner's)
const SIZE: f32 = 96.0;
const LANDED: f32 = 16.0;
/// Coming up, staying a moment, and the flight, in seconds
const APPEAR: f64 = 0.22;
const HOLD: f64 = 0.12;
const TRAVEL: f64 = 0.62;

#[derive(Clone)]
pub struct FlyLayer(gtk::Fixed);

impl FlyLayer {
    pub fn new() -> Self {
        let fixed = gtk::Fixed::builder()
            .can_target(false)
            .halign(gtk::Align::Fill)
            .valign(gtk::Align::Fill)
            .build();
        FlyLayer(fixed)
    }

    pub fn widget(&self) -> gtk::Widget {
        self.0.clone().upcast()
    }

    /// Fly `icons` (the first on top) into `target`; `landed` runs as they
    /// reach it (at once when nothing can fly)
    pub fn fly(&self, icons: Vec<gio::Icon>, target: &gtk::Widget, landed: impl FnOnce() + 'static) {
        let fixed = self.0.clone();
        let animate = gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations());
        if icons.is_empty() || !animate || !fixed.is_mapped() || fixed.width() == 0 {
            landed();
            return;
        }
        let n = icons.len().min(3);
        // (the bottom of the stack first, so the first file is on top)
        let images: Vec<gtk::Image> = icons[..n]
            .iter()
            .rev()
            .map(|icon| {
                let img = gtk::Image::builder().gicon(icon).pixel_size(SIZE as i32).css_classes(["fly-icon"]).build();
                img.set_opacity(0.0);
                fixed.put(&img, 0.0, 0.0);
                img
            })
            .collect();
        let landed: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(Some(Box::new(landed)));
        let start: Cell<Option<i64>> = Cell::new(None);
        let target = target.downgrade();
        let last_to: Rc<Cell<Option<(f32, f32)>>> = Rc::new(Cell::new(None));
        fixed.add_tick_callback(move |w, clock| {
            let now = clock.frame_time();
            let t0 = start.get().unwrap_or(now);
            start.set(Some(t0));
            let t = (now - t0) as f64 / 1_000_000.0;
            let (ww, wh) = (w.width() as f32, w.height() as f32);
            let from = (ww / 2.0, wh / 2.0);
            // where the button is now (it may still be being laid out)
            let to = target
                .upgrade()
                .filter(|b| b.is_mapped() && b.width() > 0)
                .and_then(|b| b.compute_point(w, &graphene::Point::new(b.width() as f32 / 2.0, b.height() as f32 / 2.0)))
                .map(|p| (p.x(), p.y()))
                .or_else(|| last_to.get())
                .unwrap_or((ww - 120.0, 24.0));
            last_to.set(Some(to));

            let p = (t / APPEAR).clamp(0.0, 1.0) as f32;
            let q = ((t - APPEAR - HOLD) / TRAVEL).clamp(0.0, 1.0) as f32;
            let e = ease_in_out_cubic(q);
            // an arc under them: down and round, then up into the button,
            // along a curve whose control point lies below the start, under
            // the button (it leaves heading down towards it and arrives
            // going straight up)
            let ctrl = (to.0, (from.1.max(to.1) + wh * 0.22).min(wh));
            let (x, y) = bezier(from, ctrl, to, e);
            let size = SIZE + (LANDED - SIZE) * e;
            let grow = 0.6 + 0.4 * ease_out_back(p);
            let scale = grow * size / SIZE;
            for (k, img) in images.iter().enumerate() {
                // (k from the bottom: the stack fanned a little, closing up as it goes)
                let depth = (n - 1 - k) as f32;
                let spread = 1.0 - e;
                let dx = depth * 10.0 * spread;
                let dy = -depth * 8.0 * spread;
                let rot = (depth - (n as f32 - 1.0) / 2.0) * 7.0 * spread;
                let tr = gsk::Transform::new()
                    .translate(&graphene::Point::new(x + dx, y + dy))
                    .rotate(rot)
                    .scale(scale, scale)
                    .translate(&graphene::Point::new(-SIZE / 2.0, -SIZE / 2.0));
                w.downcast_ref::<gtk::Fixed>().unwrap().set_child_transform(img, Some(&tr));
                img.set_opacity((p * if q > 0.85 { 1.0 - (q - 0.85) / 0.15 } else { 1.0 }) as f64);
            }
            if t >= APPEAR + HOLD + TRAVEL {
                let fixed = w.downcast_ref::<gtk::Fixed>().unwrap();
                for img in &images {
                    fixed.remove(img);
                }
                if let Some(f) = landed.borrow_mut().take() {
                    f();
                }
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }
}

/// The button's bounce as the files land (style.css .job-landed: up and back)
pub fn bounce(button: &gtk::Widget) {
    button.remove_css_class("job-landed");
    let b = button.clone();
    // (taken off and put on again in the next frame, so the animation starts over)
    glib::idle_add_local_once(move || {
        b.add_css_class("job-landed");
        let b2 = b.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(700), move || b2.remove_css_class("job-landed"));
    });
}

fn bezier(a: (f32, f32), c: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
    let u = 1.0 - t;
    (u * u * a.0 + 2.0 * u * t * c.0 + t * t * b.0, u * u * a.1 + 2.0 * u * t * c.1 + t * t * b.1)
}

fn ease_in_out_cubic(t: f32) -> f32 {
    if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 }
}

fn ease_out_back(t: f32) -> f32 {
    let c1 = 1.70158;
    let c3 = c1 + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

/// The icons of a transfer's first files (no more than three: a stack)
pub fn icons_of(paths: &[std::path::PathBuf]) -> Vec<gio::Icon> {
    paths
        .iter()
        .take(3)
        .map(|p| {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let is_dir = std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
            if name.ends_with(".desktop")
                && let Some(i) = crate::item::desktop_icon(p)
            {
                return i;
            }
            crate::theme_ui::file_icon(&name, is_dir, Some(p))
        })
        .collect()
}

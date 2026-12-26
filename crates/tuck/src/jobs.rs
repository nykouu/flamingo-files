// SPDX-License-Identifier: GPL-3.0-or-later
//! Background jobs: run a core operation on a worker thread, show its progress
//! in the header's job list, let the user cancel it, and ask about conflicts
//! on the UI thread while the worker waits.

use tuck_core::i18n::t;
use tuck_core::tr;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc;

use adw::prelude::*;
use gtk::glib;
use tuck_core::format;
use tuck_core::ops::{Cancel, ConflictInfo, Observer, Progress, Resolution};

enum Msg {
    Progress(Progress),
    Conflict(ConflictInfo, mpsc::Sender<(Resolution, bool)>),
}

/// Forwards core callbacks to the UI thread.
struct ChannelObserver {
    tx: async_channel::Sender<Msg>,
}

impl Observer for ChannelObserver {
    fn progress(&mut self, p: &Progress) {
        let _ = self.tx.try_send(Msg::Progress(p.clone()));
    }

    fn conflict(&mut self, c: &ConflictInfo) -> (Resolution, bool) {
        let (rtx, rrx) = mpsc::channel();
        if self.tx.send_blocking(Msg::Conflict(c.clone(), rtx)).is_err() {
            return (Resolution::Cancel, true);
        }
        // The worker blocks here until the user answers.
        rrx.recv().unwrap_or((Resolution::Cancel, true))
    }
}

pub struct Inner {
    button: gtk::MenuButton,
    list: gtk::Box,
    running: Cell<usize>,
    cancels: std::cell::RefCell<Vec<Cancel>>,
    idle_waiters: std::cell::RefCell<Vec<Box<dyn FnOnce()>>>,
    /// The layer the next job's files fly in on (crate::flyin), and their icons
    fly: std::cell::RefCell<Option<crate::flyin::FlyLayer>>,
    pending: std::cell::RefCell<Vec<gtk::gio::Icon>>,
}

/// The job list shown from the header bar.
#[derive(Clone)]
pub struct Jobs(Rc<Inner>);

impl Jobs {
    pub fn new() -> Self {
        let list = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .css_classes(["job-list"])
            .width_request(320)
            .build();
        let popover = gtk::Popover::builder().child(&list).build();
        let spinner = adw::Spinner::new();
        let button = gtk::MenuButton::builder()
            .child(&spinner)
            .popover(&popover)
            .tooltip_text(t("File Operations"))
            .visible(false)
            .build();
        button.update_property(&[gtk::accessible::Property::Label(t("File Operations"))]);
        Jobs(Rc::new(Inner {
            button,
            list,
            running: Cell::new(0),
            cancels: Default::default(),
            idle_waiters: Default::default(),
            fly: Default::default(),
            pending: Default::default(),
        }))
    }

    pub fn widget(&self) -> gtk::Widget {
        self.0.button.clone().upcast()
    }

    /// The window's layer for files flying into the button (crate::flyin)
    pub fn set_fly_layer(&self, layer: crate::flyin::FlyLayer) {
        *self.0.fly.borrow_mut() = Some(layer);
    }

    /// The next job's files (a transfer's), to fly into the button as it shows
    pub fn fly_next(&self, icons: Vec<gtk::gio::Icon>) {
        *self.0.pending.borrow_mut() = icons;
    }

    pub fn is_idle(&self) -> bool {
        self.0.running.get() == 0
    }

    /// Cancel every running job; `then` runs once they've all cleaned up.
    pub fn cancel_all(&self, then: impl FnOnce() + 'static) {
        for c in self.0.cancels.borrow().iter() {
            c.cancel();
        }
        if self.is_idle() {
            then();
        } else {
            self.0.idle_waiters.borrow_mut().push(Box::new(then));
        }
    }

    /// Open the job list (test hooks), returning its popover.
    pub fn popup(&self) -> Option<gtk::Popover> {
        if !self.0.button.is_visible() {
            return None;
        }
        self.0.button.popup();
        self.0.button.popover()
    }

    /// Run `work` on a worker thread; `done` gets its result on the UI thread.
    /// `parent` is used for conflict dialogs.
    pub fn run<T: Send + 'static>(
        &self,
        parent: &gtk::Widget,
        title: &str,
        work: impl FnOnce(&mut dyn Observer, &Cancel) -> T + Send + 'static,
        done: impl FnOnce(T) + 'static,
    ) -> Cancel {
        let cancel = Cancel::new();
        let (tx, rx) = async_channel::unbounded::<Msg>();
        let (rtx, rrx) = async_channel::bounded::<T>(1);
        let c = cancel.clone();
        std::thread::Builder::new()
            .name("tuck-job".into())
            .spawn(move || {
                let mut obs = ChannelObserver { tx };
                let result = work(&mut obs, &c);
                let _ = rtx.send_blocking(result);
            })
            .expect("spawn job thread");

        let row = JobRow::new(title, cancel.clone());
        self.0.running.set(self.0.running.get() + 1);
        self.0.cancels.borrow_mut().push(cancel.clone());
        let my_cancel = cancel.clone();

        // Show the job only if it takes noticeable time, to avoid flicker.
        // (and from then on on the app's launcher icon too: crate::launcher)
        let shown = Rc::new(Cell::new(false));
        let fly_icons = self.0.pending.take();
        let icon: Rc<Cell<Option<u64>>> = Rc::new(Cell::new(None));
        let last = Rc::new(Cell::new(0.0f64));
        let started = std::time::Instant::now();
        {
            let jobs = self.clone();
            let row = row.clone();
            let shown = shown.clone();
            let rrx = rrx.clone();
            let icon = icon.clone();
            let last = last.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
                if rrx.is_empty() && !rrx.is_closed() {
                    jobs.0.list.append(&row.root);
                    // (a transfer's files fly into the button, which bounces
                    // as they land, crate::flyin; but only for one that will
                    // take a while: fly_when)
                    let layer = jobs.0.fly.borrow().clone();
                    if let Some(layer) = layer.filter(|_| !fly_icons.is_empty()) {
                        fly_when(jobs.clone(), layer, fly_icons, rrx.clone(), last.clone(), started);
                    }
                    jobs.0.button.set_visible(true);
                    shown.set(true);
                    let id = crate::launcher::begin();
                    crate::launcher::set(id, last.get());
                    icon.set(Some(id));
                }
            });
        }

        let jobs = self.clone();
        let parent = parent.clone();
        glib::MainContext::default().spawn_local(async move {
            // Pump messages until the worker finishes.
            loop {
                let msg = futures_select(&rx, &rrx).await;
                match msg {
                    Event::Msg(Msg::Progress(p)) => {
                        row.update(&p);
                        last.set(p.fraction());
                        if let Some(id) = icon.get() {
                            crate::launcher::set(id, p.fraction());
                        }
                    }
                    Event::Msg(Msg::Conflict(info, reply)) => {
                        let answer = crate::dialogs::ask_conflict(&parent, &info).await;
                        let _ = reply.send(answer);
                    }
                    Event::Done(result) => {
                        if let Some(id) = icon.take() {
                            crate::launcher::end(id);
                        }
                        if shown.get() {
                            jobs.0.list.remove(&row.root);
                        }
                        jobs.0.running.set(jobs.0.running.get() - 1);
                        jobs.0.cancels.borrow_mut().retain(|c| !std::sync::Arc::ptr_eq(c.inner(), my_cancel.inner()));
                        if jobs.0.running.get() == 0 {
                            jobs.0.button.set_visible(false);
                            jobs.0.button.popdown();
                        }
                        done(result);
                        if jobs.is_idle() {
                            let waiters: Vec<_> = jobs.0.idle_waiters.borrow_mut().drain(..).collect();
                            for w in waiters {
                                w();
                            }
                        }
                        return;
                    }
                }
            }
        });
        cancel
    }
}

/// A transfer that is over in a few seconds has no fly-in: the files fly
/// once its progress says it will run at least FLY_MIN in all (guessed from
/// how far it has got so far, from the first FLY_GUESS of it), or when it
/// is still running at FLY_LATEST with nothing said yet (a folder still
/// being counted).
const FLY_MIN: f64 = 5.0;
const FLY_GUESS: f64 = 0.8;
const FLY_LATEST: f64 = 2.0;

fn fly_when<T: 'static>(
    jobs: Jobs,
    layer: crate::flyin::FlyLayer,
    icons: Vec<gtk::gio::Icon>,
    done: async_channel::Receiver<T>,
    fraction: Rc<Cell<f64>>,
    started: std::time::Instant,
) {
    let icons = std::cell::RefCell::new(Some(icons));
    glib::timeout_add_local(std::time::Duration::from_millis(150), move || {
        if !done.is_empty() || done.is_closed() {
            return glib::ControlFlow::Break;
        }
        let t = started.elapsed().as_secs_f64();
        let f = fraction.get();
        let long = if f > 0.0 && t >= FLY_GUESS {
            // (if it has finished counting and goes on at this pace)
            f < 1.0 && t / f >= FLY_MIN
        } else {
            t >= FLY_LATEST
        };
        if !long {
            return if t > FLY_MIN { glib::ControlFlow::Break } else { glib::ControlFlow::Continue };
        }
        if let Some(icons) = icons.borrow_mut().take() {
            let b = jobs.0.button.clone();
            let target: gtk::Widget = b.clone().upcast();
            layer.fly(icons, &target, move || crate::flyin::bounce(b.upcast_ref()));
        }
        glib::ControlFlow::Break
    });
}

enum Event<T> {
    Msg(Msg),
    Done(T),
}

/// Wait for whichever comes first: a message, or the result. Messages are
/// drained before the result so the last progress update isn't lost.
async fn futures_select<T>(rx: &async_channel::Receiver<Msg>, done: &async_channel::Receiver<T>) -> Event<T> {
    loop {
        if let Ok(m) = rx.try_recv() {
            return Event::Msg(m);
        }
        if let Ok(r) = done.try_recv() {
            return Event::Done(r);
        }
        // Sleep until either channel has something.
        let a = rx.recv();
        let b = done.recv();
        let a = std::pin::pin!(a);
        let b = std::pin::pin!(b);
        match futures_either(a, b).await {
            Either::Left(Ok(m)) => return Event::Msg(m),
            Either::Right(Ok(r)) => return Event::Done(r),
            // A closed message channel just means the worker is finishing.
            Either::Left(Err(_)) => {
                if let Ok(r) = done.recv().await {
                    return Event::Done(r);
                }
            }
            Either::Right(Err(_)) => {
                // Worker died without a result (panic). Nothing to deliver.
                std::future::pending::<()>().await;
            }
        }
    }
}

enum Either<A, B> {
    Left(A),
    Right(B),
}

async fn futures_either<A: std::future::Future, B: std::future::Future>(
    mut a: std::pin::Pin<&mut A>,
    mut b: std::pin::Pin<&mut B>,
) -> Either<A::Output, B::Output> {
    std::future::poll_fn(move |cx| {
        if let std::task::Poll::Ready(v) = a.as_mut().poll(cx) {
            return std::task::Poll::Ready(Either::Left(v));
        }
        if let std::task::Poll::Ready(v) = b.as_mut().poll(cx) {
            return std::task::Poll::Ready(Either::Right(v));
        }
        std::task::Poll::Pending
    })
    .await
}

#[derive(Clone)]
struct JobRow {
    root: gtk::Box,
    bar: gtk::ProgressBar,
    detail: gtk::Label,
}

impl JobRow {
    fn new(title: &str, cancel: Cancel) -> Self {
        let label = gtk::Label::builder()
            .label(title)
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .hexpand(true)
            .css_classes(["job-title"])
            .build();
        let stop = gtk::Button::builder()
            .icon_name("tuck-stop-symbolic")
            .tooltip_text(t("Cancel"))
            .css_classes(["flat", "circular"])
            .valign(gtk::Align::Center)
            .build();
        stop.update_property(&[gtk::accessible::Property::Label(&tr!("Cancel {}", title))]);
        stop.connect_clicked(move |b| {
            cancel.cancel();
            b.set_sensitive(false);
        });
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        top.append(&label);
        top.append(&stop);
        let bar = gtk::ProgressBar::new();
        bar.update_property(&[gtk::accessible::Property::Label(title)]);
        let detail = gtk::Label::builder().xalign(0.0).css_classes(["job-detail", "numeric"]).label(t("Preparing…")).build();
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
        root.append(&top);
        root.append(&bar);
        root.append(&detail);
        JobRow { root, bar, detail }
    }

    fn update(&self, p: &Progress) {
        self.bar.set_fraction(p.fraction());
        let text = if p.bytes_total > 0 {
            tr!("{} of {} · {} of {} items", format::size(p.bytes_done), format::size(p.bytes_total), p.files_done.min(p.files_total), p.files_total)
        } else {
            tr!("{} of {} items", p.files_done.min(p.files_total), p.files_total)
        };
        self.detail.set_label(&text);
    }
}

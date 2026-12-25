// SPDX-License-Identifier: GPL-3.0-or-later
//! `flamingo-files --render-midi IN OUT.wav`: a MIDI file played into a WAV,
//! in a process of its own (tuck_core::vgm::render runs it), for Quick Look
//! and the Info panel.
//!
//! GStreamer's FluidSynth decoder sets PortAudio up each time one is made,
//! and two made at once (the Info panel's player and Quick Look's, on two
//! of GStreamer's threads) abort the whole program in PortAudio. Here there
//! is one at a time, away from the window; a failure ends this process only.

use tuck_core::i18n::t;
use tuck_core::tr;
use gstreamer as gst;
use gstreamer::prelude::*;
use gtk::glib;

/// Exit 0 with OUT written; 1 when it couldn't be played (GStreamer's
/// FluidSynth missing, no SoundFont, not a MIDI file)
pub fn run(input: &str, output: &str) -> glib::ExitCode {
    match render(input, output) {
        Ok(()) => glib::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("flamingo-files --render-midi: {e}");
            let _ = std::fs::remove_file(format!("{output}.part"));
            glib::ExitCode::FAILURE
        }
    }
}

fn render(input: &str, output: &str) -> Result<(), String> {
    gst::init().map_err(|e| e.to_string())?;
    let part = format!("{output}.part");
    let make = |name: &str| gst::ElementFactory::make(name).build().map_err(|_| tr!("GStreamer has no {}", name));
    let src = make("filesrc")?;
    src.set_property("location", input);
    let parse = make("midiparse")?;
    let synth = make("fluiddec")?;
    // (FluidSynth's own 0.2 is quiet next to other music: about 8 dB more,
    // with room left for a full orchestra)
    synth.set_property("synth-gain", 0.5f64);
    let convert = make("audioconvert")?;
    let resample = make("audioresample")?;
    let caps = make("capsfilter")?;
    caps.set_property("caps", gst::Caps::builder("audio/x-raw").field("format", "S16LE").field("rate", 44100i32).field("channels", 2i32).build());
    let wav = make("wavenc")?;
    let sink = make("filesink")?;
    sink.set_property("location", &part);
    let pipeline = gst::Pipeline::new();
    let all = [&src, &parse, &synth, &convert, &resample, &caps, &wav, &sink];
    pipeline.add_many(all).map_err(|e| e.to_string())?;
    gst::Element::link_many(all).map_err(|e| e.to_string())?;
    pipeline.set_state(gst::State::Playing).map_err(|_| t("it couldn't be played (a SoundFont missing?)").to_string())?;
    let bus = pipeline.bus().ok_or(t("no bus"))?;
    // (no clock: as fast as it can; a long song in a few seconds)
    let result = loop {
        let Some(msg) = bus.timed_pop(gst::ClockTime::from_seconds(90)) else { break Err(t("it took too long").into()) };
        match msg.view() {
            gst::MessageView::Eos(_) => break Ok(()),
            gst::MessageView::Error(e) => break Err(e.error().to_string()),
            _ => {}
        }
    };
    let _ = pipeline.set_state(gst::State::Null);
    result?;
    std::fs::rename(&part, output).map_err(|e| e.to_string())
}

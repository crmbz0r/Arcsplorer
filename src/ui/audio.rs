//! Playing .ogg (Vorbis) and .opus sounds in the preview.
//!
//! The file is decoded on another thread with Symphonia (Opus by symphonia-opus, all in Rust),
//! then played from memory with rodio. Choosing another file stops it.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, RichText, Sense, Ui, vec2};

use super::theme::{self, SMALL};
use arcsplorer::arc::Archive;
use arcsplorer::search::Row;

pub struct Sound {
    samples: Vec<f32>,
    channels: u16,
    rate: u32,
}

impl Sound {
    fn length(&self) -> Duration {
        let frames = self.samples.len() / self.channels.max(1) as usize;
        Duration::from_secs_f64(frames as f64 / self.rate.max(1) as f64)
    }
}

/// Decodes a whole Ogg Vorbis or Ogg Opus file.
pub fn decode(bytes: Vec<u8>) -> Result<Sound, String> {
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::codecs::registry::CodecRegistry;
    use symphonia::core::common::Tier;
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let mut codecs = CodecRegistry::new();
    symphonia::default::register_enabled_codecs(&mut codecs);
    codecs.register_audio_decoder_at_tier::<symphonia_opus::OpusDecoder>(Tier::Fallback);

    let mss = MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes)), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(&Hint::new(), mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| format!("not a sound that can be played: {e}"))?;
    let track = format.default_track(TrackType::Audio).ok_or("no sound in this file")?;
    let id = track.id;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or("no sound in this file")?.clone();
    let mut decoder =
        codecs.make_audio_decoder(&params, &AudioDecoderOptions::default()).map_err(|e| format!("can't decode: {e}"))?;
    let (mut samples, mut channels, mut rate) = (Vec::new(), 0u16, 0u32);
    let mut part = Vec::new();
    while let Ok(Some(packet)) = format.next_packet() {
        if packet.track_id != id {
            continue;
        }
        // A damaged packet is skipped, as players do.
        let Ok(buf) = decoder.decode(&packet) else { continue };
        let spec = buf.spec();
        channels = spec.channels().count() as u16;
        rate = spec.rate();
        part.clear();
        buf.copy_to_vec_interleaved::<f32>(&mut part);
        samples.extend_from_slice(&part);
    }
    if samples.is_empty() || channels == 0 || rate == 0 {
        return Err("the sound is empty or could not be decoded".into());
    }
    Ok(Sound { samples, channels, rate })
}

type Pending = Arc<Mutex<Option<Result<Sound, String>>>>;

#[derive(Default)]
pub struct Audio {
    /// The file the sound belongs to.
    row: Option<Row>,
    pending: Option<Pending>,
    sound: Option<Arc<Sound>>,
    error: Option<String>,
    device: Option<rodio::MixerDeviceSink>,
    player: Option<rodio::Player>,
}

impl Audio {
    pub fn stop(&mut self) {
        if let Some(p) = self.player.take() {
            p.stop();
        }
    }

    fn start(&mut self, from: Duration, volume: f32) -> Result<(), String> {
        let Some(sound) = self.sound.clone() else { return Ok(()) };
        if self.device.is_none() {
            let mut d = rodio::DeviceSinkBuilder::open_default_sink().map_err(|e| format!("no sound output: {e}"))?;
            d.log_on_drop(false);
            self.device = Some(d);
        }
        self.stop();
        let device = self.device.as_ref().expect("opened above");
        let player = rodio::Player::connect_new(device.mixer());
        let (Some(channels), Some(rate)) = (std::num::NonZero::new(sound.channels), std::num::NonZero::new(sound.rate)) else {
            return Err("the sound has no channels".into());
        };
        player.set_volume(volume);
        player.append(rodio::buffer::SamplesBuffer::new(channels, rate, sound.samples.clone()));
        if !from.is_zero() {
            let _ = player.try_seek(from);
        }
        self.player = Some(player);
        Ok(())
    }

    /// The bar above the preview of a sound file.
    /// `volume` is the setting, for every sound.
    pub fn bar(&mut self, ui: &mut Ui, row: Row, arc: &Arc<Archive>, volume: &mut f32) {
        let vol = *volume;
        if self.row != Some(row) {
            self.stop();
            *self = Audio { device: self.device.take(), ..Default::default() };
            self.row = Some(row);
        }
        if let Some(p) = &self.pending {
            let done = p.lock().ok().and_then(|mut g| g.take());
            match done {
                Some(Ok(s)) => {
                    self.sound = Some(Arc::new(s));
                    self.pending = None;
                    if let Err(e) = self.start(Duration::ZERO, vol) {
                        self.error = Some(e);
                    }
                }
                Some(Err(e)) => {
                    self.error = Some(e);
                    self.pending = None;
                }
                None => ui.ctx().request_repaint_after(Duration::from_millis(50)),
            }
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let playing = self.player.as_ref().is_some_and(|p| !p.is_paused() && !p.empty());
            let loading = self.pending.is_some();
            let icon = if playing { "⏸ Pause" } else { "▶ Play" };
            if ui.add_enabled(!loading, egui::Button::new(icon)).clicked() {
                match (&self.player, &self.sound) {
                    (Some(p), _) if playing => p.pause(),
                    (Some(p), _) if !p.empty() => p.play(),
                    (_, Some(_)) => {
                        if let Err(e) = self.start(Duration::ZERO, vol) {
                            self.error = Some(e);
                        }
                    }
                    _ => {
                        // First play: decode the whole file on another thread.
                        let pending: Pending = Arc::default();
                        self.pending = Some(pending.clone());
                        self.error = None;
                        let (arc, file, ctx) = (arc.clone(), row.file, ui.ctx().clone());
                        std::thread::spawn(move || {
                            let result = arc.read_file(file, u64::MAX).map_err(|e| e.to_string()).and_then(|(_, b)| decode(b));
                            if let Ok(mut g) = pending.lock() {
                                *g = Some(result);
                            }
                            ctx.request_repaint();
                        });
                    }
                }
            }
            if ui.add_enabled(self.player.is_some(), egui::Button::new("■ Stop")).clicked() {
                self.stop();
            }
            // The loudness, kept for all sounds; a new sound starts at it too.
            ui.add_space(8.0);
            ui.label(RichText::new("🔊").size(SMALL).color(theme::DIM));
            let r = ui.add(egui::Slider::new(volume, 0.0..=1.0).show_value(false)).on_hover_text("Volume, for all sounds");
            if r.changed() {
                if let Some(p) = &self.player {
                    p.set_volume(*volume);
                }
            }
            ui.label(RichText::new(format!("{:.0} %", *volume * 100.0)).size(SMALL).color(theme::DIM));
            if loading {
                ui.spinner();
                ui.label(RichText::new("Decoding...").size(SMALL).color(theme::DIM));
            }
        });
        if let Some(sound) = self.sound.clone() {
            let len = sound.length();
            let pos = self.player.as_ref().filter(|p| !p.empty()).map_or(Duration::ZERO, |p| p.get_pos()).min(len);
            // A bar to see and set the position.
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), Sense::click_and_drag());
            ui.painter().rect_filled(r, 4.0, theme::RAISED);
            let part = if len.is_zero() { 0.0 } else { (pos.as_secs_f64() / len.as_secs_f64()) as f32 };
            ui.painter().rect_filled(r.with_max_x(r.left() + r.width() * part), 4.0, theme::accent());
            if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.clicked() || resp.drag_stopped()) {
                let to = len.mul_f64((((p.x - r.left()) / r.width()).clamp(0.0, 1.0)) as f64);
                match &self.player {
                    Some(pl) if !pl.empty() => {
                        let _ = pl.try_seek(to);
                    }
                    _ => {
                        if let Err(e) = self.start(to, vol) {
                            self.error = Some(e);
                        }
                    }
                }
            }
            let t = |d: Duration| format!("{}:{:02}", d.as_secs() / 60, d.as_secs() % 60);
            let what = format!("{} / {} · {} Hz · {} channel{}", t(pos), t(len), sound.rate, sound.channels, if sound.channels == 1 { "" } else { "s" });
            ui.label(RichText::new(what).size(SMALL).color(theme::DIM));
            if self.player.as_ref().is_some_and(|p| !p.empty() && !p.is_paused()) {
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
        }
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).size(SMALL).color(theme::WARN));
        }
        ui.add_space(4.0);
    }
}

#[cfg(test)]
mod tests {
    /// Decodes the first sounds of real archives:
    /// `ARCSPLORER_SOUND_ARCS="a.arc;b.arc" cargo test decodes_real -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn decodes_real_sounds() {
        let arcs = std::env::var("ARCSPLORER_SOUND_ARCS").unwrap_or_default();
        for p in arcs.split(';').filter(|p| !p.is_empty()) {
            let a = arcsplorer::arc::Archive::open(std::path::Path::new(p), 1).unwrap();
            let (mut ok, mut bad, mut seconds) = (0, 0, 0.0);
            let mut kinds = std::collections::BTreeMap::<String, usize>::new();
            for i in 0..a.files.len() as u32 {
                let ext = a.files[i as usize].ext().to_ascii_lowercase();
                if ext != "ogg" && ext != "opus" {
                    continue;
                }
                if ok + bad >= 40 {
                    break;
                }
                let (_, b) = a.read_file(i, u64::MAX).unwrap();
                let opus = b.windows(8).take(200).any(|w| w == b"OpusHead");
                *kinds.entry(format!("{ext} ({})", if opus { "Opus" } else { "Vorbis" })).or_default() += 1;
                match super::decode(b) {
                    Ok(s) => {
                        ok += 1;
                        seconds += s.length().as_secs_f64();
                    }
                    Err(e) => {
                        bad += 1;
                        println!("  {}: {e}", a.files[i as usize].name);
                    }
                }
            }
            println!("{p}: {ok} decoded ({seconds:.0} s of sound), {bad} failed, {kinds:?}");
            assert_eq!(bad, 0);
        }
    }
}

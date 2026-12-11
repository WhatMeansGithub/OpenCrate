//! DVS feature: timecode vinyl or CDs on an audio input drive the decks.
//!
//! The decoding and the deck rules are `krate_core::deck::dvs`; this file
//! keeps the settings, and runs one thread while DVS is on. That thread owns
//! the input stream (it can't move between threads), is woken by every input
//! buffer, and moves the decks. With DVS off there is no thread, no stream
//! and no position table.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use krate_core::audio::dvs::{Format, Lookup, Mode, write_timecode_wav};
use krate_core::audio::dvs_input::{self, Capture, InputDevice};
use krate_core::audio::engine::DECKS;
use krate_core::deck::dvs::{DvsChannel, DvsConfig, DvsDeckStatus};
use krate_core::library::Library;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::state::*;

/// The settings are one JSON value in OpenCrate's database.
const KEY: &str = "dvs";
/// The most the thread sleeps when no input wakes it.
const IDLE: Duration = Duration::from_millis(10);
/// No input for this long is treated as silence, so a deck doesn't keep the
/// last speed when its input goes away.
const SILENCE_AFTER: Duration = Duration::from_millis(50);
/// How often a lost or missing input is tried again.
const RETRY: Duration = Duration::from_secs(2);
const STATUS_EVERY: Duration = Duration::from_millis(40);

#[derive(Debug, Clone, Default, Serialize)]
struct DeckStatus {
    enabled: bool,
    /// Why this deck has no input.
    problem: Option<String>,
    /// What arrives (None until the input is open).
    signal: Option<DvsDeckStatus>,
}

/// What the window shows about DVS.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Status {
    enabled: bool,
    /// Opening the input and building the position tables.
    starting: bool,
    error: Option<String>,
    /// macOS refuses microphone access.
    permission_denied: bool,
    sample_rate: u32,
    channels: u32,
    /// Input buffer in frames, when OpenCrate could fix it.
    buffer: Option<u32>,
    /// Input frames lost because OpenCrate fell behind.
    dropped: u32,
    decks: [DeckStatus; DECKS],
}

/// What the window can ask of the running thread.
enum Message {
    Config(Box<DvsConfig>),
    Mode(usize, Mode),
    Stop,
}

struct Running {
    messages: Sender<Message>,
    thread: JoinHandle<()>,
}

impl Running {
    fn send(&self, message: Message) {
        let _ = self.messages.send(message);
        self.thread.thread().unpark();
    }
}

/// What the thread and the commands share.
#[derive(Default)]
struct Shared {
    status: Mutex<Status>,
    /// The settings page is showing the scopes.
    scope_asked: Mutex<Option<Instant>>,
}

#[derive(Default)]
struct Dvs {
    running: Mutex<Option<Running>>,
    shared: Arc<Shared>,
}

/// Start DVS if it was left on. Reads one setting otherwise.
pub fn init(app: &AppHandle) {
    app.manage(Dvs::default());
    let config = saved(app);
    if config.enabled
        && let Err(e) = apply(app, config)
    {
        log::warn!("{}", e.0);
    }
}

fn load(lib: &Library) -> CmdResult<DvsConfig> {
    Ok(lib
        .setting(KEY)?
        .and_then(|v| serde_json::from_str::<DvsConfig>(&v).ok())
        .unwrap_or_default()
        .sanitised())
}

fn saved(app: &AppHandle) -> DvsConfig {
    let state = app.state::<AppState>();
    locked(&state)
        .and_then(|lib| load(&lib))
        .unwrap_or_default()
}

/// Start, stop or retune the thread to match `config`.
fn apply(app: &AppHandle, config: DvsConfig) -> CmdResult<()> {
    let dvs = app.state::<Dvs>();
    let mut running = dvs
        .running
        .lock()
        .map_err(|_| CommandError("DVS is unavailable".into()))?;
    if !config.enabled {
        if let Some(r) = running.take() {
            r.send(Message::Stop);
            let _ = r.thread.join();
            log::info!("DVS off");
        }
        if let Ok(mut status) = dvs.shared.status.lock() {
            *status = Status::default();
        }
        return Ok(());
    }
    if let Some(r) = running.as_ref()
        && !r.thread.is_finished()
    {
        r.send(Message::Config(Box::new(config)));
        return Ok(());
    }
    let (messages, inbox) = mpsc::channel();
    let (app, shared) = (app.clone(), dvs.shared.clone());
    let thread = std::thread::Builder::new()
        .name("krate-dvs".into())
        .spawn(move || Session::new(app, shared, config).run(inbox))
        .map_err(|e| CommandError(format!("couldn't start the DVS thread: {e}")))?;
    *running = Some(Running { messages, thread });
    log::info!("DVS on");
    Ok(())
}

/// One deck's input in the running thread.
struct Input {
    channel: DvsChannel,
    frames: Vec<[f32; 2]>,
}

/// The input pair of each deck that is switched on.
fn input_pairs(config: &DvsConfig) -> [Option<u32>; DECKS] {
    config.decks.each_ref().map(|d| d.enabled.then_some(d.pair))
}

/// The thread's state.
struct Session {
    app: AppHandle,
    shared: Arc<Shared>,
    config: DvsConfig,
    capture: Option<Capture>,
    decks: [Option<Input>; DECKS],
    /// Position tables built so far (one per format in use).
    lookups: Vec<(Format, Arc<Lookup>)>,
    error: Option<String>,
    retry_at: Instant,
    /// When input last arrived (or was made up).
    heard_at: Instant,
}

impl Session {
    fn new(app: AppHandle, shared: Arc<Shared>, config: DvsConfig) -> Session {
        let now = Instant::now();
        Session {
            app,
            shared,
            config,
            capture: None,
            decks: Default::default(),
            lookups: Vec::new(),
            error: None,
            retry_at: now,
            heard_at: now,
        }
    }

    fn run(mut self, inbox: Receiver<Message>) {
        let mut reported = Instant::now();
        loop {
            match inbox.try_recv() {
                Ok(Message::Stop) | Err(mpsc::TryRecvError::Disconnected) => break,
                Ok(Message::Config(config)) => {
                    self.reconfigure(*config);
                    continue;
                }
                Ok(Message::Mode(deck, mode)) => {
                    if let Some(Some(input)) = self.decks.get_mut(deck) {
                        input.channel.set_mode(mode);
                    }
                    continue;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
            if self.capture.is_none() && Instant::now() >= self.retry_at {
                self.open();
            }
            // Every input buffer unparks this thread.
            std::thread::park_timeout(IDLE);
            self.pump();
            if reported.elapsed() >= STATUS_EVERY {
                reported = Instant::now();
                self.report(false);
            }
        }
        for deck in 0..DECKS {
            self.release(deck);
        }
    }

    /// Hand a deck back to its own controls.
    fn release(&mut self, deck: usize) {
        self.decks[deck] = None;
        let done = crate::features::player::drive(&self.app, |c, e| {
            c.dvs_release(e, Instant::now(), deck)
        });
        if let Ok(Err(e)) = done {
            log::warn!("DVS: {e}");
        }
    }

    fn reconfigure(&mut self, config: DvsConfig) {
        let old = std::mem::replace(&mut self.config, config);
        let new = &self.config;
        if (&old.device, old.buffer, input_pairs(&old))
            != (&new.device, new.buffer, input_pairs(new))
        {
            // Another input: open it afresh. The decks are let go first, so
            // none stays held if the new one doesn't open.
            self.capture = None;
            self.error = None;
            self.retry_at = Instant::now();
            for deck in 0..DECKS {
                self.release(deck);
            }
            return;
        }
        for deck in 0..DECKS {
            let wanted = &self.config.decks[deck];
            let keep = self.decks[deck]
                .as_mut()
                .is_none_or(|i| i.channel.reconfigure(wanted, &self.config.needle_drop));
            if !keep && let Some(rate) = self.capture.as_ref().map(|c| c.sample_rate) {
                // Another format, speed or level: a new decoder.
                self.decks[deck] = Some(self.input(deck, rate));
            }
        }
    }

    fn input(&mut self, deck: usize, rate: u32) -> Input {
        let config = self.config.decks[deck].clone();
        let format = config.format();
        let found = self.lookups.iter().find(|(f, _)| *f == format);
        let lookup = match found {
            Some((_, table)) => table.clone(),
            None => {
                // Up to about a second, and some MB.
                let table = Arc::new(Lookup::build(format));
                self.lookups.push((format, table.clone()));
                table
            }
        };
        let used = self.config.decks.each_ref().map(|d| d.format());
        self.lookups.retain(|(f, _)| used.contains(f));
        Input {
            channel: DvsChannel::new(deck, lookup, rate, config, self.config.needle_drop.clone()),
            frames: Vec::with_capacity(rate as usize / 4),
        }
    }

    /// The output's sample rate, so the input can match it.
    fn output_rate(&self) -> u32 {
        let state = self.app.state::<AppState>();
        let running = state
            .engine
            .lock()
            .ok()
            .and_then(|e| e.as_ref().map(|e| e.sample_rate()));
        running.unwrap_or_else(|| {
            locked(&state)
                .ok()
                .and_then(|lib| lib.setting("sample_rate").ok().flatten())
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
        })
    }

    fn open(&mut self) {
        self.retry_at = Instant::now() + RETRY;
        let failed = |s: &mut Session, why: String| {
            if s.error.as_deref() != Some(why.as_str()) {
                log::warn!("DVS: {why}");
            }
            s.error = Some(why);
            s.report(false);
        };
        if self.config.device.is_empty() {
            return failed(self, "choose an audio input".into());
        }
        if !self.config.decks.iter().any(|d| d.enabled) {
            return failed(self, "every deck is switched off".into());
        }
        // Not on retries, which would make the page flicker.
        if self.error.is_none() {
            self.report(true);
        }
        let pairs = input_pairs(&self.config);
        let opened = dvs_input::open(
            &self.config.device,
            &pairs,
            self.output_rate(),
            self.config.buffer,
            std::thread::current(),
        );
        let capture = match opened {
            Ok(c) => c,
            Err(e) => return failed(self, e.to_string()),
        };
        log::info!(
            "DVS input open: {} channels at {} Hz, buffer {:?}",
            capture.channels,
            capture.sample_rate,
            capture.buffer
        );
        let rate = capture.sample_rate;
        for deck in 0..DECKS {
            if self.config.decks[deck].enabled && capture.rings[deck].is_some() {
                self.decks[deck] = Some(self.input(deck, rate));
            } else {
                self.release(deck);
            }
        }
        // Building the tables took a while: what waited meanwhile is old.
        for ring in capture.rings.iter().flatten() {
            ring.drain_into(&mut Vec::new());
        }
        self.capture = Some(capture);
        self.error = None;
        self.heard_at = Instant::now();
    }

    /// Feed what has arrived to the decks.
    fn pump(&mut self) {
        if let Some(why) = self.capture.as_ref().and_then(Capture::error) {
            log::warn!("DVS input lost: {why}");
            self.error = Some(format!("the audio input stopped: {why}"));
            self.capture = None;
            self.retry_at = Instant::now() + RETRY;
        }
        let now = Instant::now();
        let silence = now.duration_since(self.heard_at);
        let mut heard = false;
        for (deck, slot) in self.decks.iter_mut().enumerate() {
            let Some(input) = slot else { continue };
            input.frames.clear();
            let ring = self.capture.as_ref().and_then(|c| c.rings[deck].as_ref());
            if let Some(ring) = ring {
                ring.drain_into(&mut input.frames);
            }
            heard |= !input.frames.is_empty();
            if input.frames.is_empty() && silence > SILENCE_AFTER {
                let rate = self.capture.as_ref().map_or(44_100, |c| c.sample_rate);
                let gap = silence.min(Duration::from_millis(100));
                let frames = (gap.as_secs_f64() * f64::from(rate)) as usize;
                input.frames.resize(frames, [0.0; 2]);
            }
            if input.frames.is_empty() {
                continue;
            }
            let Input { channel, frames } = input;
            let done = crate::features::player::drive(&self.app, |c, e| {
                channel.process(c, e, Instant::now(), frames)
            });
            match done {
                Ok(Err(e)) => log::warn!("DVS: {e}"),
                Err(e) => log::warn!("DVS: {}", e.0),
                Ok(Ok(())) => {}
            }
        }
        if heard || silence > SILENCE_AFTER {
            self.heard_at = now;
        }
    }

    fn report(&self, starting: bool) {
        let scope = self
            .shared
            .scope_asked
            .lock()
            .ok()
            .and_then(|t| *t)
            .is_some_and(|t| t.elapsed() < Duration::from_secs(1));
        let capture = self.capture.as_ref();
        let status = Status {
            enabled: true,
            starting,
            error: self.error.clone(),
            permission_denied: microphone_denied(),
            sample_rate: capture.map_or(0, |c| c.sample_rate),
            channels: capture.map_or(0, |c| c.channels),
            buffer: capture.and_then(|c| c.buffer),
            dropped: capture.map_or(0, |c| c.rings.iter().flatten().map(|r| r.dropped()).sum()),
            decks: std::array::from_fn(|deck| DeckStatus {
                enabled: self.config.decks[deck].enabled,
                problem: capture
                    .filter(|c| self.config.decks[deck].enabled && c.rings[deck].is_none())
                    .map(|c| format!("the input only has {} channels", c.channels)),
                signal: self.decks[deck].as_ref().map(|i| i.channel.status(scope)),
            }),
        };
        if let Ok(mut shown) = self.shared.status.lock() {
            *shown = status;
        }
    }
}

/// Whether macOS has been told not to let OpenCrate listen. (The input then
/// opens all the same and delivers silence.)
#[cfg(target_os = "macos")]
fn microphone_denied() -> bool {
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;
    // Makes the linker include the framework the class lives in.
    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {}
    // The value of `AVMediaTypeAudio`.
    let audio = NSString::from_str("soun");
    // SAFETY: a documented class method of AVCaptureDevice that takes a media
    // type and returns an `NSInteger`; it changes nothing and asks nothing.
    let status: isize =
        unsafe { msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: &*audio] };
    // 1 = restricted, 2 = denied.
    matches!(status, 1 | 2)
}

#[cfg(not(target_os = "macos"))]
fn microphone_denied() -> bool {
    false
}

#[tauri::command]
pub fn dvs_config(app: AppHandle) -> CmdResult<DvsConfig> {
    let state = app.state::<AppState>();
    let lib = locked(&state)?;
    load(&lib)
}

/// Save the settings and act on them: this is what switches DVS on and off.
#[tauri::command]
pub async fn dvs_set_config(app: AppHandle, config: DvsConfig) -> CmdResult<()> {
    blocking(move || {
        let config = config.sanitised();
        {
            let json = serde_json::to_string(&config)
                .map_err(|e| CommandError(format!("couldn't save the DVS settings: {e}")))?;
            let state = app.state::<AppState>();
            locked(&state)?.set_setting(KEY, &json)?;
        }
        apply(&app, config)?;
        // The decks show or hide their DVS controls.
        let _ = app.emit("dvs-changed", ());
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn dvs_devices() -> CmdResult<Vec<InputDevice>> {
    blocking(|| Ok(dvs_input::input_devices())).await
}

#[derive(Serialize)]
pub struct FormatInfo {
    name: &'static str,
    description: &'static str,
    /// A WAV of it can be saved.
    can_save: bool,
}

#[tauri::command]
pub fn dvs_formats() -> Vec<FormatInfo> {
    Format::ALL
        .iter()
        .map(|f| FormatInfo {
            name: f.name(),
            description: f.description(),
            can_save: !f.is_traktor_mk2(),
        })
        .collect()
}

/// What arrives now. With `scope`, the scopes' points too (for a second).
#[tauri::command]
pub fn dvs_status(app: AppHandle, scope: bool) -> CmdResult<Status> {
    let dvs = app.state::<Dvs>();
    if scope && let Ok(mut asked) = dvs.shared.scope_asked.lock() {
        *asked = Some(Instant::now());
    }
    dvs.shared
        .status
        .lock()
        .map(|s| s.clone())
        .map_err(|_| CommandError("DVS is unavailable".into()))
}

/// The mode picked on a deck (not saved; the setting is where it starts).
#[tauri::command]
pub fn dvs_set_mode(app: AppHandle, deck: usize, mode: String) -> CmdResult<()> {
    let dvs = app.state::<Dvs>();
    let running = dvs
        .running
        .lock()
        .map_err(|_| CommandError("DVS is unavailable".into()))?;
    if let Some(r) = running.as_ref() {
        r.send(Message::Mode(deck, Mode::from_setting(&mode)));
    }
    Ok(())
}

/// Write a timecode WAV to play from a media player.
#[tauri::command]
pub async fn dvs_save_timecode(format: String, path: String, minutes: u32) -> CmdResult<()> {
    blocking(move || {
        let format = Format::from_name(&format)
            .ok_or_else(|| CommandError(format!("unknown timecode format {format:?}")))?;
        let longest = format.length() / format.resolution();
        let seconds = minutes.saturating_mul(60).min(longest);
        Ok(write_timecode_wav(path.as_ref(), format, seconds)?)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The permission question finds its class (it would panic otherwise).
    /// It only asks for the status: no prompt, no recording.
    #[test]
    fn asking_about_microphone_access_works() {
        let _ = microphone_denied();
    }
}

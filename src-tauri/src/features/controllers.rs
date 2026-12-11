//! Controllers feature: DJ controllers over MIDI and USB HID, running
//! Mixxx's mappings. Off until switched on in Settings.
//!
//! What a mapping's controls do is in the `krate-controllers` crate; this
//! file starts and stops the support, runs the loop between it and the
//! decks, and answers the settings page. Loading and browsing go to the
//! window (`controller-load`, `controller-browse`), which knows what is
//! selected in the library.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use krate_controllers::learn::{self, Function, Session};
use krate_controllers::{
    Adapter, Command, ControlRegistry, Controllers, MappingChoice, choice_from_text,
    choice_to_text, choices_from_json, choices_to_json,
};
use krate_core::deck::{DeckAction, DeckSurface};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::features::player;
use crate::state::*;

const ENABLED: &str = "controllers_enabled";
const CHOICES: &str = "controllers_choices";
/// The vendored mappings need this file beside them.
const COMMON_SCRIPT: &str = "common-controller-scripts.js";
/// The first screen gets this long before MIDI is opened.
const START_AFTER: Duration = Duration::from_millis(1500);
/// How often the controls are read with a controller connected, and without.
const BUSY: Duration = Duration::from_millis(10);
const IDLE: Duration = Duration::from_millis(200);
/// MIDI learn ends by itself if the settings page stops asking.
const LEARN_ABANDONED: Duration = Duration::from_secs(3);
/// How long quitting waits for the lights to go out.
const QUIT_WAIT: Duration = Duration::from_secs(2);

/// Controller support while it is switched on.
struct Active {
    controllers: Arc<Controllers>,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

struct Learning {
    session: Session,
    asked_at: Instant,
}

#[derive(Default)]
struct ControllersState {
    active: Mutex<Option<Active>>,
    learning: Mutex<Option<Learning>>,
}

/// Set up at startup: MIDI is only opened if controllers are switched on,
/// and not before the window has had time to appear.
pub fn init(app: &AppHandle) {
    app.manage(ControllersState::default());
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("krate-controllers-start".into())
        .spawn(move || {
            std::thread::sleep(START_AFTER);
            match enabled(&app).and_then(|on| if on { start(&app) } else { Ok(()) }) {
                Ok(()) => {}
                Err(e) => log::warn!("controllers: {}", e.0),
            }
        });
    if let Err(e) = spawned {
        log::warn!("controllers: couldn't start: {e}");
    }
}

/// On quit: switch the lights off, without hanging on a stuck device.
pub fn shutdown(app: &AppHandle) {
    let Some(state) = app.try_state::<ControllersState>() else {
        return;
    };
    let Some(active) = state.active.lock().ok().and_then(|mut a| a.take()) else {
        return;
    };
    active.stop.store(true, Ordering::SeqCst);
    // The loop thread isn't joined: it may be waiting on this (main) thread.
    if !active.controllers.shut_down_within(QUIT_WAIT) {
        log::warn!("controllers: a MIDI device didn't close in time");
    }
}

fn enabled(app: &AppHandle) -> CmdResult<bool> {
    let state = app.state::<AppState>();
    Ok(locked(&state)?.setting(ENABLED)?.as_deref() == Some("1"))
}

fn save_setting(app: &AppHandle, key: &str, value: &str) -> CmdResult<()> {
    let state = app.state::<AppState>();
    Ok(locked(&state)?.set_setting(key, value)?)
}

fn unavailable<T>(_: T) -> CommandError {
    CommandError("controller support is unavailable after an internal error".into())
}

fn active(state: &ControllersState) -> CmdResult<MutexGuard<'_, Option<Active>>> {
    state.active.lock().map_err(unavailable)
}

/// The running controller support, if it is switched on.
fn running(app: &AppHandle) -> CmdResult<Option<Arc<Controllers>>> {
    let state = app.state::<ControllersState>();
    Ok(active(&state)?.as_ref().map(|a| a.controllers.clone()))
}

fn need_running(app: &AppHandle) -> CmdResult<Arc<Controllers>> {
    running(app)?.ok_or_else(|| CommandError("controllers are switched off".into()))
}

/// The bundled mappings (Mixxx's and OpenCrate's own, in one folder).
fn mappings_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    app.path()
        .resource_dir()
        .ok()
        .map(|d| d.join("controllers"))
        .filter(|d| d.join(COMMON_SCRIPT).is_file())
        // `cargo run` without the bundled resources: the source tree.
        .or_else(krate_controllers::default_mappings_dir)
        .ok_or_else(|| CommandError("the controller mappings are missing".into()))
}

/// Where mappings made with MIDI learn are kept.
fn own_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    Ok(data_dir(app)?.join("controller-mappings"))
}

fn start(app: &AppHandle) -> CmdResult<()> {
    let state = app.state::<ControllersState>();
    let mut slot = active(&state)?;
    if slot.is_some() {
        return Ok(());
    }
    let dir = mappings_dir(app)?;
    krate_controllers::set_mappings_dir(dir.clone());
    let choices = {
        let app_state = app.state::<AppState>();
        let stored = locked(&app_state)?.setting(CHOICES)?;
        choices_from_json(stored.as_deref().unwrap_or("{}"))
    };
    // Every control must exist before a mapping asks for it.
    let registry = ControlRegistry::new();
    let adapter = Adapter::new(&registry, &player::surface(app)?);
    let controllers = Arc::new(Controllers::start(
        registry,
        dir,
        choices,
        Default::default(),
    ));
    let stop = Arc::new(AtomicBool::new(false));
    let thread = {
        let (app, controllers, stop) = (app.clone(), controllers.clone(), stop.clone());
        std::thread::Builder::new()
            .name("krate-controllers".into())
            .spawn(move || run(&app, &controllers, adapter, &stop))
            .map_err(|e| CommandError(format!("couldn't start the controller thread: {e}")))?
    };
    *slot = Some(Active {
        controllers,
        stop,
        thread,
    });
    log::info!("controllers switched on");
    Ok(())
}

fn stop(app: &AppHandle) -> CmdResult<()> {
    stop_learning(app)?;
    let state = app.state::<ControllersState>();
    let taken = active(&state)?.take();
    let Some(active) = taken else {
        return Ok(());
    };
    active.stop.store(true, Ordering::SeqCst);
    let _ = active.thread.join();
    if !active.controllers.shut_down_within(QUIT_WAIT) {
        log::warn!("controllers: a MIDI device didn't close in time");
    }
    log::info!("controllers switched off");
    Ok(())
}

/// Between the controllers and the decks until `stop`.
fn run(app: &AppHandle, controllers: &Controllers, mut adapter: Adapter, stop: &AtomicBool) {
    let mut connected = Vec::new();
    // Devices plugged in, with or without a mapping: each is announced once.
    let mut present: Vec<String> = Vec::new();
    let mut checked: Option<Instant> = None;
    // The last failure, so a broken audio output isn't logged 100 times a second.
    let mut failure = String::new();
    while !stop.load(Ordering::SeqCst) {
        let now = Instant::now();
        if checked.is_none_or(|at| now - at >= Duration::from_secs(1)) {
            checked = Some(now);
            match eq_bands(app) {
                Ok(bands) => adapter.set_eq_bands(bands),
                Err(e) => log::warn!("controllers: {}", e.0),
            }
            abandon_learning(app);
            announce(app, controllers, &mut present);
        }
        let devices = controllers.connected();
        if devices != connected {
            for d in devices.iter().filter(|d| !connected.contains(d)) {
                log::info!("controller connected: {} ({})", d.port, d.mapping);
            }
            connected = devices;
        }
        let result = turn(app, &mut adapter, now);
        match result {
            Ok(()) => failure.clear(),
            Err(e) if e.0 != failure => {
                log::warn!("controllers: {}", e.0);
                failure = e.0;
            }
            Err(_) => {}
        }
        std::thread::sleep(if connected.is_empty() { IDLE } else { BUSY });
    }
    for command in adapter.release() {
        if let Err(e) = carry_out(app, command) {
            log::warn!("controllers: {}", e.0);
        }
    }
}

/// Tell the window about devices that weren't there a moment ago.
fn announce(app: &AppHandle, controllers: &Controllers, present: &mut Vec<String>) {
    let ports: Vec<_> = controllers
        .ports()
        .into_iter()
        .filter(|p| p.running.is_some() || !is_system_port(&p.name))
        .collect();
    for p in ports.iter().filter(|p| !present.contains(&p.name)) {
        // One with a mapping is only ready once that runs.
        if p.running.is_none() && controllers.auto_mapping(&p.name).is_some() {
            continue;
        }
        let _ = app.emit(
            "controller-connected",
            serde_json::json!({ "port": p.name, "mapped": p.running.is_some() }),
        );
    }
    *present = ports
        .into_iter()
        // Still plugged in counts, also while its mapping restarts.
        .filter(|p| {
            present.contains(&p.name)
                || p.running.is_some()
                || controllers.auto_mapping(&p.name).is_none()
        })
        .map(|p| p.name)
        .collect();
}

/// What the controllers did, done; then the state back to their lights.
fn turn(app: &AppHandle, adapter: &mut Adapter, now: Instant) -> CmdResult<()> {
    let commands = adapter.poll(&player::surface(app)?, now);
    let mut result = Ok(());
    for command in commands {
        result = result.and(carry_out(app, command));
    }
    adapter.feedback(&player::surface(app)?);
    result
}

fn carry_out(app: &AppHandle, command: Command) -> CmdResult<()> {
    let sent = match command {
        Command::Deck(action) => return player::dispatch(app, action),
        Command::Load { deck, play } => app.emit(
            "controller-load",
            serde_json::json!({ "deck": deck, "play": play }),
        ),
        Command::Browse(browse) => app.emit("controller-browse", browse),
    };
    sent.map_err(|e| CommandError(format!("couldn't tell the window: {e}")))
}

/// The number of EQ bands of the mixer chosen in Settings.
fn eq_bands(app: &AppHandle) -> CmdResult<usize> {
    let state = app.state::<AppState>();
    let lib = locked(&state)?;
    Ok(player::saved_mixer_model(&lib)?.bands.len())
}

/// The deck a controller's load goes to: the one it named, or else the first
/// free one of the window's layout (all four with four decks, else A or B). A
/// deck in use is never replaced.
fn load_target(
    decks: &[DeckSurface],
    wanted: Option<usize>,
    layout: usize,
) -> Result<usize, String> {
    let free = |i: usize| {
        decks
            .get(i)
            .is_some_and(|d| !(d.playing || d.previewing || d.scratching || d.loading))
    };
    if let Some(d) = wanted {
        if d >= decks.len() {
            return Err(format!("there is no deck {d}"));
        }
        if free(d) {
            return Ok(d);
        }
        let name = char::from(b'A' + d as u8);
        return Err(format!(
            "Deck {name} is playing: a controller doesn't replace a playing track"
        ));
    }
    let shown = if layout == 4 { 4 } else { 2 };
    (0..shown).find(|&i| free(i)).ok_or_else(|| {
        let all = if shown == 4 { "All four" } else { "Both" };
        format!("{all} decks are playing: pause one to load the track")
    })
}

/// Load the selected library track as a controller asked (see
/// [`load_target`]). `decks`: how many the window's layout has (1, 2 or 4).
#[tauri::command]
pub async fn controller_load(
    app: AppHandle,
    deck: Option<usize>,
    track_id: i64,
    play: bool,
    decks: usize,
) -> CmdResult<()> {
    blocking(move || {
        let surface = player::surface(&app)?;
        let deck = load_target(&surface.decks, deck, decks).map_err(CommandError)?;
        let before = surface.decks[deck].version;
        // The deck may be hidden: the window shows it.
        let _ = app.emit("controller-loading", deck);
        player::dispatch_wait(&app, DeckAction::LoadIdle { deck, track_id })?;
        if play && player::surface(&app)?.decks[deck].version > before {
            player::dispatch(&app, DeckAction::Play { deck })?;
        }
        Ok(())
    })
    .await
}

#[derive(Serialize)]
pub struct Device {
    port: String,
    /// The name of the mapping running now.
    running: Option<String>,
    /// "auto", "off", "file:<name>" or "own:<path>".
    choice: String,
    /// What "auto" picks.
    auto: Option<String>,
    /// A USB HID controller: only HID mappings, so no picker or learn.
    hid: bool,
    problem: Option<String>,
}

#[derive(Serialize)]
pub struct Status {
    enabled: bool,
    devices: Vec<Device>,
}

fn status(app: &AppHandle) -> CmdResult<Status> {
    let devices = running(app)?.map_or_else(Vec::new, |controllers| {
        controllers
            .ports()
            .into_iter()
            .map(|p| Device {
                choice: choice_to_text(&controllers.choice(&p.name)),
                auto: controllers.auto_mapping(&p.name),
                running: p.running,
                hid: p.hid,
                problem: p.problem,
                port: p.name,
            })
            // The computer's own ports (IAC and such) aren't controllers.
            .filter(|d| d.running.is_some() || d.auto.is_some() || !is_system_port(&d.port))
            .collect()
    });
    Ok(Status {
        enabled: enabled(app)?,
        devices,
    })
}

fn is_system_port(port: &str) -> bool {
    [
        "Network Session",
        "IAC Driver",
        "Midi Through",
        "Microsoft GS Wavetable",
    ]
    .iter()
    .any(|s| port.contains(s))
}

#[tauri::command]
pub async fn controllers_status(app: AppHandle) -> CmdResult<Status> {
    blocking(move || status(&app)).await
}

#[tauri::command]
pub async fn controllers_set_enabled(app: AppHandle, on: bool) -> CmdResult<Status> {
    blocking(move || {
        save_setting(&app, ENABLED, if on { "1" } else { "0" })?;
        if on {
            start(&app)?
        } else {
            stop(&app)?
        }
        status(&app)
    })
    .await
}

/// Look for devices again, reopening every one.
#[tauri::command]
pub fn controllers_rescan(app: AppHandle) -> CmdResult<()> {
    need_running(&app)?.refresh();
    Ok(())
}

#[tauri::command]
pub fn controllers_set_choice(app: AppHandle, port: String, choice: String) -> CmdResult<()> {
    let controllers = need_running(&app)?;
    controllers.set_choice(&port, choice_from_text(&choice));
    save_setting(&app, CHOICES, &choices_to_json(&controllers.choices()))
}

#[derive(Serialize)]
pub struct MappingOption {
    /// As [`Device::choice`].
    value: String,
    name: String,
    /// Made with MIDI learn.
    own: bool,
}

/// The mappings to choose from: OpenCrate's own first, then the bundled.
#[tauri::command]
pub async fn controllers_mappings(app: AppHandle) -> CmdResult<Vec<MappingOption>> {
    blocking(move || {
        let own_dir = own_dir(&app)?;
        let mut out: Vec<MappingOption> = krate_controllers::own::all(&own_dir)
            .into_iter()
            .map(|m| MappingOption {
                value: choice_to_text(&MappingChoice::Own(krate_controllers::own::path(
                    &own_dir, &m.id,
                ))),
                name: m.name,
                own: true,
            })
            .collect();
        out.extend(
            krate_controllers::all_mappings(&mappings_dir(&app)?, None)
                .into_iter()
                .filter_map(|(name, path)| {
                    let file = path.file_name()?.to_string_lossy().into_owned();
                    Some(MappingOption {
                        value: choice_to_text(&MappingChoice::File(file)),
                        name,
                        own: false,
                    })
                }),
        );
        Ok(out)
    })
    .await
}

/// Delete a mapping made with MIDI learn; its devices go back to automatic.
#[tauri::command]
pub async fn controllers_delete_mapping(app: AppHandle, value: String) -> CmdResult<()> {
    blocking(move || {
        let MappingChoice::Own(path) = choice_from_text(&value) else {
            return Err(CommandError("only your own mappings can be deleted".into()));
        };
        if path.parent() != Some(own_dir(&app)?.as_path()) {
            return Err(CommandError("this isn't one of your own mappings".into()));
        }
        std::fs::remove_file(&path)
            .map_err(|e| CommandError(format!("couldn't delete {}: {e}", path.display())))?;
        log::info!("controller mapping deleted: {}", path.display());
        let Some(controllers) = running(&app)? else {
            return Ok(());
        };
        for (device, choice) in controllers.choices() {
            if choice == MappingChoice::Own(path.clone()) {
                // A device's key works as its port name.
                controllers.set_choice(&device, MappingChoice::Auto);
            }
        }
        save_setting(&app, CHOICES, &choices_to_json(&controllers.choices()))
    })
    .await
}

/// What MIDI learn can assign.
#[tauri::command]
pub fn controllers_functions() -> Vec<Function> {
    learn::functions()
}

/// Watch `port` for a control to give `control` to. Until it is heard or
/// stopped, controllers don't act on the decks.
#[tauri::command]
pub fn controllers_learn_start(app: AppHandle, port: String, control: String) -> CmdResult<()> {
    let controllers = need_running(&app)?;
    let session = Session::new(&port, &control)
        .ok_or_else(|| CommandError(format!("{control} can't be learned")))?;
    let state = app.state::<ControllersState>();
    *state.learning.lock().map_err(unavailable)? = Some(Learning {
        session,
        asked_at: Instant::now(),
    });
    controllers.set_monitor(true);
    controllers.set_learning(true);
    Ok(())
}

fn stop_learning(app: &AppHandle) -> CmdResult<()> {
    let state = app.state::<ControllersState>();
    if state.learning.lock().map_err(unavailable)?.take().is_some()
        && let Some(controllers) = running(app)?
    {
        controllers.set_learning(false);
        controllers.set_monitor(false);
    }
    Ok(())
}

fn abandon_learning(app: &AppHandle) {
    let state = app.state::<ControllersState>();
    let abandoned = state.learning.lock().is_ok_and(|l| {
        l.as_ref()
            .is_some_and(|l| l.asked_at.elapsed() > LEARN_ABANDONED)
    });
    if abandoned && let Err(e) = stop_learning(app) {
        log::warn!("controllers: {}", e.0);
    }
}

#[tauri::command]
pub fn controllers_learn_stop(app: AppHandle) -> CmdResult<()> {
    stop_learning(&app)
}

#[derive(Serialize)]
pub struct Learned {
    /// What the control did before, now replaced.
    before: Vec<String>,
}

/// None while nothing has been heard; asked a few times a second.
#[tauri::command]
pub async fn controllers_learn_poll(app: AppHandle) -> CmdResult<Option<Learned>> {
    blocking(move || {
        let controllers = need_running(&app)?;
        let state = app.state::<ControllersState>();
        let (saved, port) = {
            let mut learning = state.learning.lock().map_err(unavailable)?;
            let Some(l) = learning.as_mut() else {
                return Err(CommandError("MIDI learn was stopped".into()));
            };
            l.asked_at = Instant::now();
            let Some(heard) = l.session.hear(controllers.take_monitored(), Instant::now()) else {
                return Ok(None);
            };
            let port = l.session.port.clone();
            let saved = learn::save(
                &own_dir(&app)?,
                &krate_controllers::all_mappings(&mappings_dir(&app)?, None),
                &controllers.choice(&port),
                &l.session,
                &heard,
            )
            .map_err(CommandError)?;
            log::info!(
                "controller mapping saved: {} ({})",
                saved.path.display(),
                l.session.label
            );
            (saved, port)
        };
        stop_learning(&app)?;
        let file = saved
            .path
            .file_name()
            .map(|f| f.to_string_lossy().into_owned());
        controllers.set_choice(&port, MappingChoice::Own(saved.path));
        // Already running this file: start it again with the new row.
        if let Some(file) = file {
            controllers.reload(&file);
        }
        save_setting(&app, CHOICES, &choices_to_json(&controllers.choices()))?;
        Ok(Some(Learned {
            before: saved.before,
        }))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_load_goes_to_a_free_deck_of_the_layout() {
        let mut decks: [DeckSurface; 4] = Default::default();
        assert_eq!(load_target(&decks, None, 2), Ok(0));
        assert_eq!(load_target(&decks, Some(3), 4), Ok(3));
        decks[0].playing = true;
        decks[1].loading = true;
        for layout in [1, 2] {
            let full = load_target(&decks, None, layout).unwrap_err();
            assert!(full.starts_with("Both decks"), "{full}");
        }
        assert_eq!(load_target(&decks, None, 4), Ok(2));
        decks[2].previewing = true;
        decks[3].scratching = true;
        let full = load_target(&decks, None, 4).unwrap_err();
        assert!(full.starts_with("All four"), "{full}");
        for (deck, name) in ["Deck A", "Deck B", "Deck C", "Deck D"].iter().enumerate() {
            let error = load_target(&decks, Some(deck), 4).unwrap_err();
            assert!(error.starts_with(name), "{error}");
        }
        assert!(load_target(&decks, Some(4), 4).is_err());
    }
}

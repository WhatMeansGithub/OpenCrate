//! Settings: every option, read and saved in OpenCrate's database.

use serde::Serialize;
use tauri::State;

use crate::state::*;

/// A secret (an online service's token). Behaves as a plain string over IPC
/// and in the database, but prints as "<hidden>" so it can't end up in a log
/// through `{:?}`.
#[derive(Clone, Default, Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() {
            "<none>"
        } else {
            "<hidden>"
        })
    }
}

/// App settings, as shown on the Settings screen.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct Settings {
    /// How audio files are backed up before OpenCrate changes their tags.
    pub file_backup_mode: krate_core::backup::files::Mode,
    /// Colour theme: "system" (follows the device's light/dark setting), "dark",
    /// "light", "gray", "contrast" or "winamp".
    pub theme: String,
    /// Accent colour as `#rrggbb` ("" = the theme's own).
    pub accent: String,
    /// The app icon: an id from `app_icon_data` ("default" = the bundled one).
    pub app_icon: String,
    /// Write Tidy's changes straight into Rekordbox's database (with a
    /// backup), instead of leaving them for Rekordbox's "Reload Tag".
    pub write_rekordbox_db: bool,
    /// Keep Engine DJ's library in step with Tidy's changes.
    pub write_engine_db: bool,
    /// Put artwork found online into the files without asking, for exact
    /// matches only (off by default; every change is backed up and undoable).
    pub art_auto_apply: bool,
    /// The user's Discogs token for artwork lookups ("" = Discogs not used).
    pub discogs_token: Secret,
    /// Artwork sources the user switched off: "local", "itunes", "deezer",
    /// "discogs", "musicbrainz".
    pub art_sources_off: Vec<String>,
    /// "auto" (install updates), "notify" (ask) or "off" (don't check).
    pub update_mode: String,
    /// An update version the user chose to skip ("" = none).
    pub skipped_update: String,
    /// Deck waveform colours: "blue", "triband" or "rgb".
    pub waveform_style: String,
    /// Track list preview: "behind" the title or in its own "column".
    pub list_wave_place: String,
    /// Track list preview colours: "blue", "triband" or "rgb".
    pub list_wave_style: String,
    /// Track list preview: "full" (mirrored) or "half".
    pub list_wave_shape: String,
    /// Where music brought in from a USB stick is copied ("" = the default,
    /// an `OpenCrate` folder in the system's Music folder). Files that are
    /// already on this computer are never copied there.
    pub import_folder: String,
    /// Which library's cues and loops a song uses: "rekordbox", "engine" or
    /// "own" (none imported: make your own in OpenCrate).
    pub versions_cues: String,
    /// Which library's beatgrid: "rekordbox", "engine" or "own" (OpenCrate
    /// analyses). Every grid is kept either way.
    pub versions_grid: String,
    /// Whose copy wins when a song has both: "stick" or "computer".
    pub versions_place: String,
    /// What merging duplicate songs keeps: "rekordbox", "engine" or "own".
    pub versions_merge: String,
    /// Engine DJ profile editor: "own" (OpenCrate's look) or "engine"
    /// (copies Engine DJ's window).
    pub engine_profile_style: String,
    /// "simple", "single", "double" or "quad".
    pub player_layout: String,
    /// The player's performance view.
    pub player_performance: bool,
    /// EQ shown as "knobs" or kill "buttons".
    pub eq_controls: String,
    /// Mixer whose EQ the decks model (`audio::eq::MODELS` id).
    pub mixer_model: String,
    /// Player at startup: "maximized", "minimized" or "remember".
    pub player_start: String,
    /// Minimize the player while Sync, Tidy, Backups or Settings is open.
    pub player_minimize_elsewhere: bool,
    /// Whether the player was minimized last (for "remember").
    pub player_minimized: bool,
    /// Album art in the track list and on decks.
    pub show_artwork: bool,
    /// Track list row height in pixels (smaller fits more tracks).
    pub row_height: u32,
    /// Audio output device id ("" = the system default).
    pub audio_output: String,
    /// Library screen layout (sidebar width, column order and widths) as
    /// JSON owned by the frontend; "" = defaults.
    pub library_layout: String,
    /// Waveform frame rate cap in fps; 0 = the display's rate.
    pub frame_cap: u32,
    /// Cap while on battery; 0 = same as `frame_cap`.
    pub frame_cap_battery: u32,
    /// Analyser BPM range: "auto" (today's behaviour) or one of `BPM_RANGES`.
    pub bpm_range: String,
    /// Key display: "original", "sharps", "flats", "open" or "camelot".
    pub key_notation: String,
    /// Output sample rate in Hz; 0 = the device's own.
    pub sample_rate: u32,
    /// Output buffer in frames; 0 = the device's own.
    pub buffer_size: u32,
    /// Output channel pair: 0 = 1/2, 1 = 3/4, ...
    pub output_channels: u32,
    /// A loaded track starts at its "cue" or at its "start".
    pub track_start: String,
    /// Deck sync: "bar", "beat" or "tempo".
    pub sync_mode: String,
    /// Sync button: "toggle" or "shift" (shift+click switches sync off).
    pub sync_button: String,
    /// Snap new cues and loops to the grid: "off", "1/4", "1/2", "1" or "4" beats.
    pub quantize: String,
    /// Deck times: "static" (original track time) or "dynamic" (scaled by pitch).
    pub time_format: String,
    /// Seconds of track shown on the deck waveform.
    pub waveform_zoom: u32,
    /// Cues the library shows and syncs: "both", "hot" or "memory".
    pub cue_types: String,
    /// Hold the decks' mix at full scale instead of letting it clip.
    pub limiter: bool,
    /// Show each deck's peak level in dB.
    pub meter_db: bool,
    /// "internal" (OpenCrate mixes) or "external" (each deck on its own
    /// outputs, for a hardware mixer).
    pub output_mode: String,
    /// Headphone channel pair (0 = 1/2, ...), None = no headphone output.
    pub cue_channels: Option<u32>,
    /// Channel pairs of decks A to D with an external mixer.
    pub deck_a_channels: u32,
    pub deck_b_channels: u32,
    pub deck_c_channels: u32,
    pub deck_d_channels: u32,
    /// "smooth" (both full in the middle), "power", "linear" or "cut".
    pub crossfader_curve: String,
    /// The channel volume faders: "linear", "gradual" or "fast".
    pub fader_curve: String,
    /// Bars in a phrase, for the decks' phrase tracker: "4", "8", "16", "32".
    pub phrase_bars: String,
}

/// Choice settings added in M3c: (key, allowed values, default). The first
/// field of each row is also the `Settings` field name.
pub(crate) const CHOICES: &[(&str, &[&str], &str)] = &[
    (
        "bpm_range",
        &["auto", "58-115", "68-135", "78-155", "88-175", "98-195"],
        "auto",
    ),
    (
        "key_notation",
        &["original", "sharps", "flats", "open", "camelot"],
        "original",
    ),
    ("track_start", &["cue", "start"], "cue"),
    ("sync_mode", &["bar", "beat", "tempo"], "beat"),
    ("sync_button", &["toggle", "shift"], "toggle"),
    ("quantize", &["off", "1/4", "1/2", "1", "4"], "1"),
    ("time_format", &["static", "dynamic"], "static"),
    ("cue_types", &["both", "hot", "memory"], "both"),
    (OUTPUT_MODE, &["internal", "external"], "internal"),
    (
        CROSSFADER_CURVE,
        &["smooth", "power", "linear", "cut"],
        "smooth",
    ),
    (FADER_CURVE, &["linear", "gradual", "fast"], "linear"),
    ("phrase_bars", &["4", "8", "16", "32"], "16"),
];
pub(crate) const OUTPUT_MODE: &str = "output_mode";
pub(crate) const CROSSFADER_CURVE: &str = "crossfader_curve";
pub(crate) const FADER_CURVE: &str = "fader_curve";
pub(crate) const CUE_CHANNELS: &str = "cue_channels";
pub(crate) const DECK_A_CHANNELS: &str = "deck_a_channels";
pub(crate) const DECK_B_CHANNELS: &str = "deck_b_channels";
pub(crate) const DECK_C_CHANNELS: &str = "deck_c_channels";
pub(crate) const DECK_D_CHANNELS: &str = "deck_d_channels";
pub(crate) const SAMPLE_RATES: &[u32] = &[0, 44100, 48000, 88200, 96000];
pub(crate) const BUFFER_SIZES: &[u32] = &[0, 128, 256, 512, 1024, 2048];
pub(crate) const OUTPUT_PAIRS: std::ops::RangeInclusive<u32> = 0..=7;
pub(crate) const WAVEFORM_ZOOMS: std::ops::RangeInclusive<u32> = 2..=60;
pub(crate) const WAVEFORM_ZOOM_DEFAULT: u32 = 8;

fn choice(lib: &krate_core::library::Library, key: &str) -> CmdResult<String> {
    let found = CHOICES.iter().find(|c| c.0 == key);
    let default = found.map(|c| c.2).unwrap_or_default();
    Ok(lib
        .setting(key)?
        .filter(|v| found.is_some_and(|c| c.1.contains(&v.as_str())))
        .unwrap_or_else(|| default.to_string()))
}

fn number(
    lib: &krate_core::library::Library,
    key: &str,
    ok: impl Fn(u32) -> bool,
    default: u32,
) -> CmdResult<u32> {
    Ok(lib
        .setting(key)?
        .and_then(|v| v.parse().ok())
        .filter(|v| ok(*v))
        .unwrap_or(default))
}

pub(crate) const FILE_BACKUP_MODE: &str = "file_backup_mode";

pub(crate) const THEME: &str = "theme";
pub(crate) const ACCENT: &str = "accent";
pub(crate) const APP_ICON: &str = "app_icon";

/// The saved app icon id, for startup.
pub(crate) fn saved_app_icon(app: &tauri::AppHandle) -> Option<String> {
    use tauri::Manager;
    let state = app.state::<AppState>();
    let lib = locked(&state).ok()?;
    lib.setting(APP_ICON).ok()?
}

/// `#rrggbb`, or empty.
fn valid_accent(c: &str) -> bool {
    c.is_empty()
        || (c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|d| d.is_ascii_hexdigit()))
}

pub(crate) const WRITE_REKORDBOX_DB: &str = "write_rekordbox_db";

pub(crate) const WRITE_ENGINE_DB: &str = "write_engine_db";

pub(crate) const ART_AUTO_APPLY: &str = "art_auto_apply";
pub(crate) const DISCOGS_TOKEN: &str = "discogs_token";
/// The artwork sources that are on, comma separated. Unset = the fast ones:
/// this computer, iTunes and Deezer. MusicBrainz and Discogs are slower and
/// opt-in. (Replaces an older "switched off" list that started as everything
/// on.)
pub(crate) const ART_SOURCES_ON: &str = "art_sources_on";
const ART_SOURCES_ALL: [&str; 5] = ["local", "itunes", "deezer", "discogs", "musicbrainz"];
const ART_SOURCES_DEFAULT: &str = "local,itunes,deezer";

/// The imported library (source id) whose edits made in OpenCrate also go
/// straight into the other libraries; "" = none, edits stay in the library
/// they were made in until a sync (Settings → Sync). Read it with
/// `Library::primary_library`, which knows the default.
pub(crate) const PRIMARY_LIBRARY: &str = krate_core::library::PRIMARY_LIBRARY;

pub(crate) const UPDATE_MODE: &str = "update_mode";

pub(crate) const UPDATE_MODES: &[&str] = &["auto", "notify", "off"];

pub(crate) const SKIPPED_UPDATE: &str = "skipped_update";

pub(crate) const WAVEFORM_STYLE: &str = "waveform_style";

pub(crate) const WAVEFORM_STYLES: &[&str] = &["blue", "triband", "rgb"];

pub(crate) const LIST_WAVE_PLACE: &str = "list_wave_place";

pub(crate) const LIST_WAVE_PLACES: &[&str] = &["behind", "column"];

pub(crate) const LIST_WAVE_STYLE: &str = "list_wave_style";

pub(crate) const LIST_WAVE_SHAPE: &str = "list_wave_shape";

pub(crate) const LIST_WAVE_SHAPES: &[&str] = &["full", "half"];

pub(crate) const IMPORT_FOLDER: &str = "import_folder";

pub(crate) const ENGINE_PROFILE_STYLE: &str = "engine_profile_style";

pub(crate) const ENGINE_PROFILE_STYLES: &[&str] = &["own", "engine"];

pub(crate) const PLAYER_LAYOUT: &str = "player_layout";

pub(crate) const PLAYER_LAYOUTS: &[&str] = &["simple", "single", "double", "quad"];

pub(crate) const PLAYER_PERFORMANCE: &str = "player_performance";

pub(crate) const EQ_CONTROLS: &str = "eq_controls";

pub(crate) const EQ_CONTROL_KINDS: &[&str] = &["knobs", "buttons"];

pub(crate) const MIXER_MODEL: &str = "mixer_model";

pub(crate) const PLAYER_START: &str = "player_start";

pub(crate) const PLAYER_STARTS: &[&str] = &["maximized", "minimized", "remember"];

// Stored under a new key: before 0.1.4 every settings save wrote "off" for
// it, which would otherwise hide the new default (on) from existing users.
pub(crate) const PLAYER_MINIMIZE_ELSEWHERE: &str = "minimize_other_screens";

pub(crate) const PLAYER_MINIMIZED: &str = "player_minimized";

pub(crate) const SHOW_ARTWORK: &str = "show_artwork";

// Both on unless turned off.
pub(crate) const LIMITER: &str = "limiter";

pub(crate) const METER_DB: &str = "meter_db";

// Since 0.1.5 (default 24 px). Before, every settings save wrote the old
// default (28) as if chosen; only a different size is carried over.
pub(crate) const ROW_HEIGHT: &str = "list_row_height";

pub(crate) const OLD_ROW_HEIGHT: &str = "row_height";

pub(crate) const ROW_HEIGHT_DEFAULT: u32 = 24;

pub(crate) const AUDIO_OUTPUT: &str = "audio_output";

pub(crate) const LIBRARY_LAYOUT: &str = "library_layout";

pub(crate) const ROW_HEIGHTS: std::ops::RangeInclusive<u32> = 18..=40;

pub(crate) const FRAME_CAP: &str = "frame_cap";

pub(crate) const FRAME_CAP_BATTERY: &str = "frame_cap_battery";

/// Frame rate caps offered in Settings (0 = none / same). Below 60 the
/// waveforms stutter too much to be useful.
pub(crate) const FRAME_CAPS: &[u32] = &[0, 120, 60];

pub(crate) const THEMES: &[&str] = &["system", "dark", "light", "gray", "contrast", "winamp"];

/// The setting that says first-run setup was finished or skipped.
const SETUP_DONE: &str = "setup_done";

/// Whether to offer first-run setup: only on a fresh install, i.e. it was
/// never finished or skipped and nothing is in any library yet. Existing
/// installs never get it forced on them (Settings has "Run setup again").
#[tauri::command]
pub fn setup_needed(state: State<'_, AppState>) -> CmdResult<bool> {
    let lib = locked(&state)?;
    if lib.setting(SETUP_DONE)?.is_some() {
        return Ok(false);
    }
    Ok(lib
        .sources()?
        .iter()
        .all(|s| s.kind == krate_core::model::SourceKind::OpenCrate && s.track_count == 0))
}

/// Remember that setup was finished or skipped, so it isn't offered again.
#[tauri::command]
pub fn setup_finish(state: State<'_, AppState>) -> CmdResult<()> {
    locked(&state)?.set_setting(SETUP_DONE, "1")?;
    log::info!("first-run setup finished or skipped");
    Ok(())
}

/// Whether the libraries are kept in step (Settings → Sync → Keep everything
/// in step: passing on, taking back and mirroring deletions all on). Tidy and
/// others use it to skip choosing a library when everything is mirrored.
#[tauri::command]
pub fn libraries_in_step(app: tauri::AppHandle, state: State<'_, AppState>) -> CmdResult<bool> {
    let lib = locked(&state)?;
    let push = lib.setting(crate::push::PUSH)?.as_deref() != Some("0");
    let mirror = lib.setting(crate::push::MIRROR)?.as_deref() == Some("1");
    drop(lib);
    Ok(push && mirror && crate::pull::enabled(&app))
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> CmdResult<Settings> {
    let lib = locked(&state)?;
    let mode = match lib.setting(FILE_BACKUP_MODE)?.as_deref() {
        Some("full") => krate_core::backup::files::Mode::Full,
        _ => krate_core::backup::files::Mode::Tags,
    };
    let theme = lib
        .setting(THEME)?
        .filter(|t| THEMES.contains(&t.as_str()))
        .unwrap_or_else(|| "dark".to_string());
    let accent = lib
        .setting(ACCENT)?
        .filter(|c| valid_accent(c))
        .unwrap_or_default();
    let app_icon = lib
        .setting(APP_ICON)?
        .filter(|i| crate::app_icon::exists(i))
        .unwrap_or_else(|| crate::app_icon::DEFAULT.to_string());
    // On unless turned off.
    let write_rekordbox_db = lib.setting(WRITE_REKORDBOX_DB)?.as_deref() != Some("0");
    let write_engine_db = lib.setting(WRITE_ENGINE_DB)?.as_deref() != Some("0");
    // Off unless turned on.
    let art_auto_apply = lib.setting(ART_AUTO_APPLY)?.as_deref() == Some("1");
    let discogs_token = Secret(lib.setting(DISCOGS_TOKEN)?.unwrap_or_default());
    let on = lib
        .setting(ART_SOURCES_ON)?
        .unwrap_or_else(|| ART_SOURCES_DEFAULT.to_string());
    let art_sources_off: Vec<String> = ART_SOURCES_ALL
        .iter()
        .filter(|k| !on.split(',').any(|o| o == **k))
        .map(|k| k.to_string())
        .collect();
    let update_mode = lib
        .setting(UPDATE_MODE)?
        .filter(|m| UPDATE_MODES.contains(&m.as_str()))
        .unwrap_or_else(|| "notify".to_string());
    let skipped_update = lib.setting(SKIPPED_UPDATE)?.unwrap_or_default();
    let waveform_style = lib
        .setting(WAVEFORM_STYLE)?
        .filter(|s| WAVEFORM_STYLES.contains(&s.as_str()))
        .unwrap_or_else(|| "blue".to_string());
    let list_wave_place = lib
        .setting(LIST_WAVE_PLACE)?
        .filter(|s| LIST_WAVE_PLACES.contains(&s.as_str()))
        .unwrap_or_else(|| "behind".to_string());
    let list_wave_style = lib
        .setting(LIST_WAVE_STYLE)?
        .filter(|s| WAVEFORM_STYLES.contains(&s.as_str()))
        .unwrap_or_else(|| "blue".to_string());
    let list_wave_shape = lib
        .setting(LIST_WAVE_SHAPE)?
        .filter(|s| LIST_WAVE_SHAPES.contains(&s.as_str()))
        .unwrap_or_else(|| "full".to_string());
    let import_folder = lib.setting(IMPORT_FOLDER)?.unwrap_or_default();
    let versions = lib.version_defaults()?;
    let engine_profile_style = lib
        .setting(ENGINE_PROFILE_STYLE)?
        .filter(|s| ENGINE_PROFILE_STYLES.contains(&s.as_str()))
        .unwrap_or_else(|| "own".to_string());
    let player_layout = lib
        .setting(PLAYER_LAYOUT)?
        .filter(|s| PLAYER_LAYOUTS.contains(&s.as_str()))
        .unwrap_or_else(|| "single".to_string());
    // Off unless turned on.
    let player_performance = lib.setting(PLAYER_PERFORMANCE)?.as_deref() == Some("1");
    let eq_controls = lib
        .setting(EQ_CONTROLS)?
        .filter(|s| EQ_CONTROL_KINDS.contains(&s.as_str()))
        .unwrap_or_else(|| "knobs".to_string());
    let mixer_model = crate::features::player::saved_mixer_model(&lib)?
        .id
        .to_string();
    let player_start = lib
        .setting(PLAYER_START)?
        .filter(|s| PLAYER_STARTS.contains(&s.as_str()))
        .unwrap_or_else(|| "maximized".to_string());
    // On unless turned off.
    let player_minimize_elsewhere = lib.setting(PLAYER_MINIMIZE_ELSEWHERE)?.as_deref() != Some("0");
    let player_minimized = lib.setting(PLAYER_MINIMIZED)?.as_deref() == Some("1");
    // On unless turned off.
    let show_artwork = lib.setting(SHOW_ARTWORK)?.as_deref() != Some("0");
    let parse = |v: Option<String>| {
        v.and_then(|v| v.parse::<u32>().ok())
            .filter(|h| ROW_HEIGHTS.contains(h))
    };
    let row_height = match parse(lib.setting(ROW_HEIGHT)?) {
        Some(h) => h,
        None => parse(lib.setting(OLD_ROW_HEIGHT)?)
            .filter(|h| *h != 28)
            .unwrap_or(ROW_HEIGHT_DEFAULT),
    };
    let audio_output = lib.setting(AUDIO_OUTPUT)?.unwrap_or_default();
    let library_layout = lib.setting(LIBRARY_LAYOUT)?.unwrap_or_default();
    let cap = |key: &str, default: u32| -> CmdResult<u32> {
        Ok(lib
            .setting(key)?
            .and_then(|v| v.parse().ok())
            // 30 fps was offered in development builds; 60 is the floor now.
            .map(|v: u32| if v > 0 && v < 60 { 60 } else { v })
            .filter(|v| FRAME_CAPS.contains(v))
            .unwrap_or(default))
    };
    // Display rate normally; 60 fps on battery saves power.
    let frame_cap = cap(FRAME_CAP, 0)?;
    let frame_cap_battery = cap(FRAME_CAP_BATTERY, 60)?;
    Ok(Settings {
        file_backup_mode: mode,
        theme,
        accent,
        app_icon,
        write_rekordbox_db,
        write_engine_db,
        art_auto_apply,
        discogs_token,
        art_sources_off,
        update_mode,
        skipped_update,
        waveform_style,
        list_wave_place,
        list_wave_style,
        list_wave_shape,
        import_folder,
        versions_cues: versions.cues.as_str().into(),
        versions_grid: versions.grid.as_str().into(),
        versions_place: versions.place.as_str().into(),
        versions_merge: versions.merge.as_str().into(),
        engine_profile_style,
        player_layout,
        player_performance,
        eq_controls,
        mixer_model,
        player_start,
        player_minimize_elsewhere,
        player_minimized,
        show_artwork,
        row_height,
        audio_output,
        library_layout,
        frame_cap,
        frame_cap_battery,
        bpm_range: choice(&lib, "bpm_range")?,
        key_notation: choice(&lib, "key_notation")?,
        sample_rate: number(&lib, "sample_rate", |v| SAMPLE_RATES.contains(&v), 0)?,
        buffer_size: number(&lib, "buffer_size", |v| BUFFER_SIZES.contains(&v), 0)?,
        output_channels: number(&lib, "output_channels", |v| OUTPUT_PAIRS.contains(&v), 0)?,
        track_start: choice(&lib, "track_start")?,
        sync_mode: choice(&lib, "sync_mode")?,
        sync_button: choice(&lib, "sync_button")?,
        quantize: choice(&lib, "quantize")?,
        time_format: choice(&lib, "time_format")?,
        waveform_zoom: number(
            &lib,
            "waveform_zoom",
            |v| WAVEFORM_ZOOMS.contains(&v),
            WAVEFORM_ZOOM_DEFAULT,
        )?,
        cue_types: choice(&lib, "cue_types")?,
        limiter: lib.setting(LIMITER)?.as_deref() != Some("0"),
        meter_db: lib.setting(METER_DB)?.as_deref() != Some("0"),
        output_mode: choice(&lib, OUTPUT_MODE)?,
        cue_channels: lib
            .setting(CUE_CHANNELS)?
            .and_then(|v| v.parse().ok())
            .filter(|v| OUTPUT_PAIRS.contains(v)),
        deck_a_channels: number(&lib, DECK_A_CHANNELS, |v| OUTPUT_PAIRS.contains(&v), 0)?,
        deck_b_channels: number(&lib, DECK_B_CHANNELS, |v| OUTPUT_PAIRS.contains(&v), 1)?,
        deck_c_channels: number(&lib, DECK_C_CHANNELS, |v| OUTPUT_PAIRS.contains(&v), 2)?,
        deck_d_channels: number(&lib, DECK_D_CHANNELS, |v| OUTPUT_PAIRS.contains(&v), 3)?,
        crossfader_curve: choice(&lib, CROSSFADER_CURVE)?,
        fader_curve: choice(&lib, FADER_CURVE)?,
        phrase_bars: choice(&lib, "phrase_bars")?,
    })
}

#[tauri::command]
pub fn set_settings(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    settings: Settings,
) -> CmdResult<()> {
    let value = match settings.file_backup_mode {
        krate_core::backup::files::Mode::Full => "full",
        krate_core::backup::files::Mode::Tags => "tags",
    };
    if !PLAYER_LAYOUTS.contains(&settings.player_layout.as_str()) {
        return Err(CommandError(format!(
            "unknown player layout {:?}",
            settings.player_layout
        )));
    }
    if !WAVEFORM_STYLES.contains(&settings.waveform_style.as_str()) {
        return Err(CommandError(format!(
            "unknown waveform style {:?}",
            settings.waveform_style
        )));
    }
    if !LIST_WAVE_PLACES.contains(&settings.list_wave_place.as_str())
        || !WAVEFORM_STYLES.contains(&settings.list_wave_style.as_str())
        || !LIST_WAVE_SHAPES.contains(&settings.list_wave_shape.as_str())
    {
        return Err(CommandError("unknown track list waveform option".into()));
    }
    if !settings.import_folder.is_empty()
        && (settings.import_folder.len() > 1024
            || !std::path::Path::new(&settings.import_folder).is_absolute())
    {
        return Err(CommandError(
            "the import folder must be a full folder path".into(),
        ));
    }
    let versions = {
        use krate_core::library::versions::{Place, Prefer, VersionDefaults};
        let bad = || CommandError("unknown choice for which library's data a song uses".into());
        VersionDefaults {
            cues: Prefer::parse(&settings.versions_cues).ok_or_else(bad)?,
            grid: Prefer::parse(&settings.versions_grid).ok_or_else(bad)?,
            place: Place::parse(&settings.versions_place).ok_or_else(bad)?,
            merge: Prefer::parse(&settings.versions_merge).ok_or_else(bad)?,
        }
    };
    if !ENGINE_PROFILE_STYLES.contains(&settings.engine_profile_style.as_str()) {
        return Err(CommandError("unknown Engine DJ settings style".into()));
    }
    if settings.library_layout.len() > 16_384 {
        return Err(CommandError("library layout is too large".into()));
    }
    if !PLAYER_STARTS.contains(&settings.player_start.as_str()) {
        return Err(CommandError(format!(
            "unknown player start {:?}",
            settings.player_start
        )));
    }
    if !EQ_CONTROL_KINDS.contains(&settings.eq_controls.as_str()) {
        return Err(CommandError(format!(
            "unknown EQ controls {:?}",
            settings.eq_controls
        )));
    }
    let mixer_model = crate::features::player::check_mixer_model(&settings.mixer_model)?;
    if !UPDATE_MODES.contains(&settings.update_mode.as_str()) {
        return Err(CommandError(format!(
            "unknown update mode {:?}",
            settings.update_mode
        )));
    }
    if !FRAME_CAPS.contains(&settings.frame_cap)
        || !FRAME_CAPS.contains(&settings.frame_cap_battery)
    {
        return Err(CommandError("unknown frame rate cap".into()));
    }
    let chosen = [
        ("bpm_range", &settings.bpm_range),
        ("key_notation", &settings.key_notation),
        ("track_start", &settings.track_start),
        ("sync_mode", &settings.sync_mode),
        ("sync_button", &settings.sync_button),
        ("quantize", &settings.quantize),
        ("time_format", &settings.time_format),
        ("cue_types", &settings.cue_types),
        (OUTPUT_MODE, &settings.output_mode),
        (CROSSFADER_CURVE, &settings.crossfader_curve),
        (FADER_CURVE, &settings.fader_curve),
        ("phrase_bars", &settings.phrase_bars),
    ];
    for (key, value) in chosen {
        let allowed = CHOICES
            .iter()
            .find(|c| c.0 == key)
            .map(|c| c.1)
            .unwrap_or(&[]);
        if !allowed.contains(&value.as_str()) {
            return Err(CommandError(format!("unknown {key} {value:?}")));
        }
    }
    if !SAMPLE_RATES.contains(&settings.sample_rate)
        || !BUFFER_SIZES.contains(&settings.buffer_size)
        || !OUTPUT_PAIRS.contains(&settings.output_channels)
        || !WAVEFORM_ZOOMS.contains(&settings.waveform_zoom)
        || settings
            .cue_channels
            .is_some_and(|c| !OUTPUT_PAIRS.contains(&c))
        || !OUTPUT_PAIRS.contains(&settings.deck_a_channels)
        || !OUTPUT_PAIRS.contains(&settings.deck_b_channels)
        || !OUTPUT_PAIRS.contains(&settings.deck_c_channels)
        || !OUTPUT_PAIRS.contains(&settings.deck_d_channels)
    {
        return Err(CommandError(
            "audio or waveform setting out of range".into(),
        ));
    }
    if !THEMES.contains(&settings.theme.as_str()) {
        return Err(CommandError(format!("unknown theme {:?}", settings.theme)));
    }
    if !crate::app_icon::exists(&settings.app_icon) {
        return Err(CommandError(format!(
            "unknown app icon {:?}",
            settings.app_icon
        )));
    }
    if !valid_accent(&settings.accent) {
        return Err(CommandError(format!(
            "unknown colour {:?}",
            settings.accent
        )));
    }
    let mut lib = locked(&state)?;
    lib.set_setting(FILE_BACKUP_MODE, value)?;
    let flag = |on: bool| if on { "1" } else { "0" };
    lib.set_setting(WRITE_REKORDBOX_DB, flag(settings.write_rekordbox_db))?;
    lib.set_setting(WRITE_ENGINE_DB, flag(settings.write_engine_db))?;
    lib.set_setting(ART_AUTO_APPLY, flag(settings.art_auto_apply))?;
    lib.set_setting(DISCOGS_TOKEN, settings.discogs_token.0.trim())?;
    let on: Vec<&str> = ART_SOURCES_ALL
        .iter()
        .copied()
        .filter(|k| !settings.art_sources_off.iter().any(|o| o == k))
        .collect();
    lib.set_setting(ART_SOURCES_ON, &on.join(","))?;
    lib.set_setting(UPDATE_MODE, &settings.update_mode)?;
    lib.set_setting(SKIPPED_UPDATE, &settings.skipped_update)?;
    lib.set_setting(WAVEFORM_STYLE, &settings.waveform_style)?;
    lib.set_setting(LIST_WAVE_PLACE, &settings.list_wave_place)?;
    lib.set_setting(LIST_WAVE_STYLE, &settings.list_wave_style)?;
    lib.set_setting(LIST_WAVE_SHAPE, &settings.list_wave_shape)?;
    lib.set_setting(IMPORT_FOLDER, &settings.import_folder)?;
    lib.set_version_defaults(&versions)?;
    lib.set_setting(ENGINE_PROFILE_STYLE, &settings.engine_profile_style)?;
    lib.set_setting(PLAYER_LAYOUT, &settings.player_layout)?;
    lib.set_setting(PLAYER_PERFORMANCE, flag(settings.player_performance))?;
    lib.set_setting(EQ_CONTROLS, &settings.eq_controls)?;
    lib.set_setting(MIXER_MODEL, &mixer_model)?;
    lib.set_setting(PLAYER_START, &settings.player_start)?;
    lib.set_setting(
        PLAYER_MINIMIZE_ELSEWHERE,
        flag(settings.player_minimize_elsewhere),
    )?;
    lib.set_setting(PLAYER_MINIMIZED, flag(settings.player_minimized))?;
    lib.set_setting(SHOW_ARTWORK, flag(settings.show_artwork))?;
    lib.set_setting(LIMITER, flag(settings.limiter))?;
    lib.set_setting(METER_DB, flag(settings.meter_db))?;
    lib.set_setting(
        ROW_HEIGHT,
        &settings
            .row_height
            .clamp(*ROW_HEIGHTS.start(), *ROW_HEIGHTS.end())
            .to_string(),
    )?;
    lib.set_setting(THEME, &settings.theme)?;
    lib.set_setting(ACCENT, &settings.accent)?;
    let icon_changed = lib
        .setting(APP_ICON)?
        .unwrap_or_else(|| crate::app_icon::DEFAULT.into())
        != settings.app_icon;
    lib.set_setting(APP_ICON, &settings.app_icon)?;
    let output_changed = lib.setting(AUDIO_OUTPUT)?.unwrap_or_default() != settings.audio_output;
    // Compared as read, so a setting saved for the first time with its
    // default doesn't restart the audio output.
    let before_mode = crate::features::player::saved_output_settings(&lib)?;
    lib.set_setting(AUDIO_OUTPUT, &settings.audio_output)?;
    lib.set_setting(LIBRARY_LAYOUT, &settings.library_layout)?;
    lib.set_setting(FRAME_CAP, &settings.frame_cap.to_string())?;
    lib.set_setting(FRAME_CAP_BATTERY, &settings.frame_cap_battery.to_string())?;
    for (key, value) in [
        ("bpm_range", &settings.bpm_range),
        ("key_notation", &settings.key_notation),
        ("track_start", &settings.track_start),
        ("sync_mode", &settings.sync_mode),
        ("sync_button", &settings.sync_button),
        ("quantize", &settings.quantize),
        ("time_format", &settings.time_format),
        ("cue_types", &settings.cue_types),
        (OUTPUT_MODE, &settings.output_mode),
        (CROSSFADER_CURVE, &settings.crossfader_curve),
        (FADER_CURVE, &settings.fader_curve),
        ("phrase_bars", &settings.phrase_bars),
    ] {
        lib.set_setting(key, value)?;
    }
    lib.set_setting("sample_rate", &settings.sample_rate.to_string())?;
    lib.set_setting("buffer_size", &settings.buffer_size.to_string())?;
    lib.set_setting("output_channels", &settings.output_channels.to_string())?;
    lib.set_setting("waveform_zoom", &settings.waveform_zoom.to_string())?;
    // "" = no headphones.
    let cue = settings.cue_channels.map(|c| c.to_string());
    lib.set_setting(CUE_CHANNELS, &cue.unwrap_or_default())?;
    lib.set_setting(DECK_A_CHANNELS, &settings.deck_a_channels.to_string())?;
    lib.set_setting(DECK_B_CHANNELS, &settings.deck_b_channels.to_string())?;
    lib.set_setting(DECK_C_CHANNELS, &settings.deck_c_channels.to_string())?;
    lib.set_setting(DECK_D_CHANNELS, &settings.deck_d_channels.to_string())?;
    let output_changed =
        output_changed || crate::features::player::saved_output_settings(&lib)? != before_mode;
    drop(lib);
    if icon_changed {
        log::info!("app icon: {}", settings.app_icon);
        crate::app_icon::apply(&app, &settings.app_icon);
    }
    crate::features::player::settings_saved(
        &app,
        &mixer_model,
        settings.limiter,
        (&settings.crossfader_curve, &settings.fader_curve),
        output_changed,
        krate_core::deck::DeckSettings::from_values(
            &settings.track_start,
            &settings.sync_mode,
            &settings.sync_button,
            &settings.quantize,
        ),
    )?;
    Ok(())
}

/// The folder music from a USB stick is copied into: the one chosen in
/// Settings, else `OpenCrate` inside the system's Music folder.
pub(crate) fn import_dir(app: &tauri::AppHandle) -> CmdResult<std::path::PathBuf> {
    use tauri::Manager;
    let state = app.state::<AppState>();
    let chosen = locked(&state)?.setting(IMPORT_FOLDER)?.unwrap_or_default();
    if !chosen.is_empty() {
        return Ok(chosen.into());
    }
    let music = app
        .path()
        .audio_dir()
        .map_err(|e| CommandError(format!("can't find the Music folder: {e}")))?;
    Ok(music.join("OpenCrate"))
}

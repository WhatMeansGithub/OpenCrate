// Akai APC Key 25 mk2 and APC mini mk2: openDJ's instrument deck and
// Groove Box, not the DJ decks. Shared by both mappings; each model below
// says where its controls are.
//
// Both APCs show up as two MIDI ports. Their keys (Key 25) or note pads
// (mini, in its own Note or Drum mode) come in on the "Keys" / "Notes" port,
// which has no mapping, so openDJ opens it as a keyboard and it plays the
// instrument deck like any keyboard. These mappings run on the "Control"
// port: the pad grid, knobs or faders and buttons. Messages and colours are
// from Akai's published communication protocol for each model.
//
// The grid, top row first:
//
//   rows 1-2   the Groove Box's 16 pads (steps 1-8 and 9-16, or the sounds
//              in Play mode, or the grooves and kits), in its colours
//   row 3      pick the Groove Box row the steps edit (SHIFT + pad: mute it)
//   row 4      (mini) mute the Groove Box's rows 1-8
//   2 rows     the instrument's step sequencer: steps 1-8 and 9-16 of the
//              pattern being edited (SHIFT + pad: the pattern ends there)
//   2 rows     (mini) the instrument's pads 1-8 (bottom) and 9-16
//
// Knobs (Key 25) or faders (mini) 1-8 turn the instrument's knobs on the
// page the deck shows; VOLUME, PAN and SEND switch them to the Groove Box
// rows' level, pan and decay, and DEVICE back to the instrument. SHIFT
// turns the knobs finely. The mini's ninth fader is the instrument deck's
// volume.
//
//   UP / DOWN           previous / next preset (SHIFT: pattern A-D)
//   LEFT / RIGHT        knob page before / after (SHIFT: the Groove Box on
//                       the deck before / after)
//   DEVICE              knobs on the instrument (SHIFT: its own window)
//   scene 1, 2, 3       Groove Box pads: Steps, Play, Grooves (SHIFT + 1: a
//                       new random riff for the sequencer, + 2: undo it)
//   scene 4, 5          arpeggiator (SHIFT: hold) / scale on or off
//   PLAY                the Groove Box's deck (SHIFT: the sequencer)
//   REC                 record the Groove Box pads (SHIFT: into the sequencer)
//   STOP ALL CLIPS      stop both (SHIFT: empty the Groove Box row)
//
// The mini has no PLAY, REC or STOP ALL buttons: its scene buttons 6-8 are
// PLAY (SHIFT: record the pads), the sequencer (SHIFT: record into it) and
// STOP ALL.

var AkaiAPC = {};

// The colour palette's numbers (the velocity of a pad's Note On).
AkaiAPC.COLOR = {OFF: 0, GREY: 1, WHITE: 3, RED: 5, ORANGE: 9, YELLOW: 13, GREEN: 21,
    CYAN: 37, BLUE: 45, PURPLE: 49, MAGENTA: 53, LILAC: 116};
// A pad's brightness or blink is the channel of its Note On.
AkaiAPC.DIM = 0x90; // 10 %
AkaiAPC.LOW = 0x91; // 25 %
AkaiAPC.FULL = 0x96; // 100 %
AkaiAPC.BLINK = 0x9E; // blinking, 1/4
// The single-colour buttons: velocity 0 off, 1 on, 2 blinking.
AkaiAPC.LED_ON = 1;
AkaiAPC.LED_BLINK = 2;

// The Groove Box's rows, each in its own colour (as on screen).
AkaiAPC.ROW_COLORS = [AkaiAPC.COLOR.RED, AkaiAPC.COLOR.ORANGE, AkaiAPC.COLOR.YELLOW,
    AkaiAPC.COLOR.GREEN, AkaiAPC.COLOR.CYAN, AkaiAPC.COLOR.BLUE, AkaiAPC.COLOR.PURPLE,
    AkaiAPC.COLOR.MAGENTA];

// [GrooveN],padK_color (crates/engine/src/groove_pads.rs, light) as
// [channel, velocity].
AkaiAPC.grooveLight = function(v) {
    const C = AkaiAPC.COLOR;
    if (v >= 1 && v <= 8) {
        return [AkaiAPC.FULL, AkaiAPC.ROW_COLORS[v - 1]];
    }
    if (v >= 13 && v <= 20) {
        return [AkaiAPC.LOW, AkaiAPC.ROW_COLORS[v - 13]];
    }
    switch (v) {
    case 9: return [AkaiAPC.FULL, C.WHITE]; // the step playing
    case 10: return [AkaiAPC.FULL, C.LILAC]; // picked
    case 11: return [AkaiAPC.DIM, C.WHITE]; // could be picked, beat marks
    case 12: return [AkaiAPC.BLINK, C.LILAC]; // waiting for the bar
    default: return [AkaiAPC.FULL, C.OFF];
    }
};

// What the knobs or faders set, beside the instrument's knobs: a Groove
// Box row's control, and how far one knob step moves it.
AkaiAPC.TARGETS = {
    VOLUME: "level",
    PAN: "pan",
    SEND: "decay",
};
// How far one step of a knob (of 127 a turn) moves what it turns, of its
// whole range, and with SHIFT.
AkaiAPC.STEP = 1 / 100;
AkaiAPC.FINE_STEP = 1 / 500;
// A fader takes over what it sets once it comes this close to it.
AkaiAPC.PICKUP = 0.04;
AkaiAPC.DECKS = 4;
AkaiAPC.REFRESH_MS = 50;

// The Key 25 mk2: a 5 x 8 grid, notes 0x00-0x27 from the bottom left;
// eight endless knobs sending relative steps (1-63 up, 65-127 down).
AkaiAPC.KEY25 = {
    model: 0x4E,
    rows: 5,
    grid: {groove: 0, select: 2, mute: null, seq: 3, pads: null},
    knobs: [0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37],
    faders: [],
    master: null,
    // Track buttons 1-8, as printed under them.
    track: {0x40: "UP", 0x41: "DOWN", 0x42: "LEFT", 0x43: "RIGHT",
        0x44: "VOLUME", 0x45: "PAN", 0x46: "SEND", 0x47: "DEVICE"},
    // Scene launch 1-5, STOP ALL CLIPS, PLAY, REC.
    scene: {0x52: "STEPS", 0x53: "PLAY_PADS", 0x54: "GROOVES", 0x55: "ARP", 0x56: "SCALE",
        0x51: "STOP_ALL", 0x5B: "PLAY", 0x5D: "REC"},
    shift: 0x62,
};

// The mini mk2: an 8 x 8 grid, notes 0x00-0x3F from the bottom left; nine
// faders.
AkaiAPC.MINI = {
    model: 0x4F,
    rows: 8,
    grid: {groove: 0, select: 2, mute: 3, seq: 4, pads: 6},
    knobs: [],
    faders: [0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37],
    master: 0x38,
    track: {0x64: "VOLUME", 0x65: "PAN", 0x66: "SEND", 0x67: "DEVICE",
        0x68: "UP", 0x69: "DOWN", 0x6A: "LEFT", 0x6B: "RIGHT"},
    // Scene launch 1-8: the mini has no PLAY, REC or STOP ALL of its own.
    scene: {0x70: "STEPS", 0x71: "PLAY_PADS", 0x72: "GROOVES", 0x73: "ARP", 0x74: "SCALE",
        0x75: "PLAY", 0x76: "SEQ", 0x77: "STOP_ALL"},
    shift: 0x7A,
};

// One APC: `model` is AkaiAPC.KEY25 or AkaiAPC.MINI.
AkaiAPC.Controller = function(model) {
    this.m = model;
};

AkaiAPC.Controller.prototype.init = function(_id) {
    KeyboardInstrument.init();
    this.shift = false;
    this.target = "DEVICE";
    this.grooveDeck = 0;
    this.held = {};
    // Where each fader was, and whether it has picked up what it sets.
    this.faderAt = {};
    this.faderHas = {};
    this.sent = {};
    // Akai's introduction message, as the protocol asks of a host.
    midi.sendSysexMsg([0xF0, 0x47, 0x7F, this.m.model, 0x60, 0x00, 0x04, 0x00, 0x01, 0x00, 0x00, 0xF7]);
    this.pickDeck(0);
    this.dark();
    this.timer = engine.beginTimer(AkaiAPC.REFRESH_MS, () => this.refresh());
    this.refresh();
};

AkaiAPC.Controller.prototype.shutdown = function() {
    engine.stopTimer(this.timer);
    this.dark();
};

// Every light off.
AkaiAPC.Controller.prototype.dark = function() {
    for (let n = 0; n < this.m.rows * 8; n++) {
        midi.sendShortMsg(AkaiAPC.FULL, n, 0);
    }
    for (const n of Object.keys(this.m.track).concat(Object.keys(this.m.scene))) {
        midi.sendShortMsg(0x90, Number(n), 0);
    }
    this.sent = {};
};

// The Groove Box --------------------------------------------------------

AkaiAPC.Controller.prototype.isGroove = function(d) {
    return engine.getValue("[Groove" + (d + 1) + "]", "enabled") > 0;
};

// The Groove Box `step` decks along from the one followed (0: that one if
// it still is a Groove Box, else the first).
AkaiAPC.Controller.prototype.pickDeck = function(step) {
    if (step === 0) {
        if (this.isGroove(this.grooveDeck)) {
            return;
        }
        for (let d = 0; d < AkaiAPC.DECKS; d++) {
            if (this.isGroove(d)) {
                this.grooveDeck = d;
                return;
            }
        }
        return;
    }
    for (let i = 1; i < AkaiAPC.DECKS; i++) {
        const d = (this.grooveDeck + step * i + AkaiAPC.DECKS * i) % AkaiAPC.DECKS;
        if (this.isGroove(d)) {
            this.grooveDeck = d;
            return;
        }
    }
};

AkaiAPC.Controller.prototype.groove = function() {
    return this.isGroove(this.grooveDeck) ? "[Groove" + (this.grooveDeck + 1) + "]" : null;
};

AkaiAPC.Controller.prototype.grooveChannel = function() {
    return "[Channel" + (this.grooveDeck + 1) + "]";
};

AkaiAPC.Controller.prototype.grooveRow = function() {
    const g = this.groove();
    return g ? Math.max(1, Math.min(8, Math.round(engine.getValue(g, "row_selected")))) : 1;
};

// The instrument's sequencer ---------------------------------------------

// The pattern being edited, 1-4.
AkaiAPC.Controller.prototype.slot = function() {
    return Math.round(engine.getValue(KeyboardInstrument.G, "seq_slot")) + 1;
};

AkaiAPC.Controller.prototype.stepPattern = function(by) {
    const s = Math.max(0, Math.min(3, this.slot() - 1 + by));
    engine.setValue(KeyboardInstrument.G, "seq_slot", s);
};

// The grid -------------------------------------------------------------

// The grid row (0 at the top) and column of pad note `n`.
AkaiAPC.Controller.prototype.place = function(n) {
    return [this.m.rows - 1 - Math.floor(n / 8), n % 8];
};

AkaiAPC.Controller.prototype.note = function(row, col) {
    return (this.m.rows - 1 - row) * 8 + col;
};

AkaiAPC.Controller.prototype.pad = function(_channel, control, value, status) {
    const down = (status & 0xF0) === 0x90 && value > 0;
    const [row, col] = this.place(control);
    const grid = this.m.grid;
    const G = KeyboardInstrument.G;
    this.held[control] = down;
    const g = this.groove();
    if (row === grid.groove || row === grid.groove + 1) {
        if (g) {
            const k = (row - grid.groove) * 8 + col + 1;
            engine.setValue(g, "pad" + k, down ? value / 127 : 0);
        }
        return;
    }
    if (grid.pads !== null && (row === grid.pads || row === grid.pads + 1)) {
        // Pad 1 at the bottom left.
        const k = (grid.pads + 1 - row) * 8 + col + 1;
        engine.setValue(G, "pad_" + k, down ? 1 : 0);
        return;
    }
    if (!down) {
        return;
    }
    if (row === grid.select && g) {
        if (this.shift) {
            KeyboardInstrument.toggle(g, "row" + (col + 1) + "_mute");
        } else {
            engine.setValue(g, "row_selected", col + 1);
        }
    } else if (grid.mute !== null && row === grid.mute && g) {
        KeyboardInstrument.toggle(g, "row" + (col + 1) + "_mute");
    } else if (row === grid.seq || row === grid.seq + 1) {
        const step = (row - grid.seq) * 8 + col + 1;
        const s = this.slot();
        if (this.shift) {
            engine.setValue(G, "seq" + s + "_len", step);
        } else {
            KeyboardInstrument.toggle(G, "seq" + s + "_on_" + step);
        }
    }
};

// Knobs and faders -----------------------------------------------------

// The control knob or fader `k` (0-7) sets now: [group, key], or null for
// the instrument's knob (which KeyboardInstrument looks after).
AkaiAPC.Controller.prototype.knobTarget = function(k) {
    const key = AkaiAPC.TARGETS[this.target];
    const g = this.groove();
    if (!key || !g) {
        return null;
    }
    return [g, "row" + (k + 1) + "_" + key];
};

// Knob k moved by `amount` of its range.
AkaiAPC.Controller.prototype.turn = function(k, amount) {
    const t = this.knobTarget(k);
    if (!t) {
        KeyboardInstrument.turnKnob(k, amount);
        return;
    }
    const v = Math.min(1, Math.max(0, engine.getParameter(t[0], t[1]) + amount));
    engine.setParameter(t[0], t[1], v);
};

AkaiAPC.Controller.prototype.knob = function(_channel, control, value) {
    const k = this.m.knobs.indexOf(control);
    if (k < 0) {
        return;
    }
    const steps = value < 64 ? value : value - 128;
    this.turn(k, steps * (this.shift ? AkaiAPC.FINE_STEP : AkaiAPC.STEP));
};

// [group, key] fader `control` sets now, or null.
AkaiAPC.Controller.prototype.faderTarget = function(control) {
    if (control === this.m.master) {
        const ch = KeyboardInstrument.channel();
        return ch ? [ch, "volume"] : null;
    }
    const k = this.m.faders.indexOf(control);
    if (k < 0) {
        return null;
    }
    const t = this.knobTarget(k);
    if (t) {
        return t;
    }
    const n = KeyboardInstrument.page() * KeyboardInstrument.KNOBS + k + 1;
    if (!KeyboardInstrument.deck() || n > KeyboardInstrument.count()) {
        return null;
    }
    return [KeyboardInstrument.G, "parameter" + n];
};

// A fader moves what it sets once it reaches it (or passes it), so a page
// or target change doesn't make the sound jump.
AkaiAPC.Controller.prototype.fader = function(_channel, control, value) {
    const t = this.faderTarget(control);
    const v = value / 127;
    const was = this.faderAt[control];
    this.faderAt[control] = v;
    if (!t) {
        return;
    }
    const id = t.join(",");
    if (this.faderHas[control] !== id) {
        const now = engine.getParameter(t[0], t[1]);
        const crossed = was !== undefined && (was - now) * (v - now) <= 0;
        if (Math.abs(v - now) > AkaiAPC.PICKUP && !crossed) {
            return;
        }
        this.faderHas[control] = id;
    }
    engine.setParameter(t[0], t[1], v);
    if (t[0] === KeyboardInstrument.G) {
        // The screenless twin of a knob turn: what moved, for the deck.
        KeyboardInstrument.touched = this.m.faders.indexOf(control);
        KeyboardInstrument.touchedUntil = Date.now() + KeyboardInstrument.SHOW_MS;
    }
};

// Buttons --------------------------------------------------------------

AkaiAPC.Controller.prototype.button = function(_channel, control, value, status) {
    const down = (status & 0xF0) === 0x90 && value > 0;
    if (control === this.m.shift) {
        this.shift = down;
        return;
    }
    if (!down) {
        return;
    }
    const role = this.m.track[control] || this.m.scene[control];
    if (role) {
        this.press(role);
    }
};

AkaiAPC.Controller.prototype.press = function(role) {
    const G = KeyboardInstrument.G;
    const g = this.groove();
    const shift = this.shift;
    switch (role) {
    case "UP":
    case "DOWN":
        if (shift) {
            this.stepPattern(role === "UP" ? -1 : 1);
        } else {
            KeyboardInstrument.stepPreset(role === "UP" ? -1 : 1);
        }
        break;
    case "LEFT":
    case "RIGHT":
        if (shift) {
            this.pickDeck(role === "LEFT" ? -1 : 1);
        } else {
            KeyboardInstrument.stepPage(role === "LEFT" ? -1 : 1);
        }
        break;
    case "VOLUME":
    case "PAN":
    case "SEND":
        this.target = role;
        break;
    case "DEVICE":
        if (shift) {
            KeyboardInstrument.editor();
        } else {
            this.target = "DEVICE";
        }
        break;
    case "STEPS":
    case "PLAY_PADS":
    case "GROOVES":
        if (shift && role === "STEPS") {
            KeyboardInstrument.dice();
        } else if (shift && role === "PLAY_PADS") {
            KeyboardInstrument.diceUndo();
        } else if (g) {
            engine.setValue(g, "pad_mode", ["STEPS", "PLAY_PADS", "GROOVES"].indexOf(role));
        }
        break;
    case "ARP":
        if (shift) {
            KeyboardInstrument.arpHold();
        } else {
            KeyboardInstrument.arp();
        }
        break;
    case "SCALE":
        KeyboardInstrument.scale();
        break;
    case "PLAY":
        // SHIFT + PLAY: the sequencer, or on the mini (which has a
        // button of its own for that, and no REC) record the pads.
        if (shift && this.m.scene[0x5D] === "REC") {
            this.toggleSequencer();
        } else if (shift) {
            this.recordGroove();
        } else if (g) {
            KeyboardInstrument.toggle(this.grooveChannel(), "play");
        }
        break;
    case "SEQ":
        if (shift) {
            KeyboardInstrument.recordSequence();
        } else {
            this.toggleSequencer();
        }
        break;
    case "REC":
        if (shift) {
            KeyboardInstrument.recordSequence();
        } else {
            this.recordGroove();
        }
        break;
    case "STOP_ALL":
        if (shift) {
            if (g) {
                KeyboardInstrument.press(g, "row_clear");
            }
        } else {
            if (g) {
                engine.setValue(this.grooveChannel(), "play", 0);
            }
            KeyboardInstrument.stop();
        }
        break;
    }
};

AkaiAPC.Controller.prototype.toggleSequencer = function() {
    KeyboardInstrument.toggle(KeyboardInstrument.G, "seq");
};

// Record what the Groove Box pads play; they switch to Play to do it.
AkaiAPC.Controller.prototype.recordGroove = function() {
    const g = this.groove();
    if (!g) {
        return;
    }
    const on = engine.getValue(g, "record") > 0 ? 0 : 1;
    engine.setValue(g, "record", on);
    if (on) {
        engine.setValue(g, "pad_mode", 1);
    }
};

// Lights ---------------------------------------------------------------

// Sends `velocity` on `status` to `note`, if it isn't showing already.
AkaiAPC.Controller.prototype.light = function(status, note, velocity) {
    const want = status * 256 + velocity;
    if (this.sent[note] !== want) {
        this.sent[note] = want;
        midi.sendShortMsg(status, note, velocity);
    }
};

AkaiAPC.Controller.prototype.refresh = function() {
    this.pickDeck(0);
    const grid = this.m.grid;
    const G = KeyboardInstrument.G;
    const C = AkaiAPC.COLOR;
    const g = this.groove();
    const pad = (row, col, light) => this.light(light[0], this.note(row, col), light[1]);
    const off = [AkaiAPC.FULL, C.OFF];

    // The Groove Box's pads, rows and mutes.
    const selected = this.grooveRow();
    for (let col = 0; col < 8; col++) {
        for (let r = 0; r < 2; r++) {
            const k = r * 8 + col + 1;
            const v = g ? Math.round(engine.getValue(g, "pad" + k + "_color")) : 0;
            pad(grid.groove + r, col, AkaiAPC.grooveLight(v));
        }
        const muted = g && engine.getValue(g, "row" + (col + 1) + "_mute") > 0;
        let rowLight = off;
        if (g) {
            if (col + 1 === selected) {
                rowLight = [muted ? AkaiAPC.BLINK : AkaiAPC.FULL, AkaiAPC.ROW_COLORS[col]];
            } else {
                rowLight = muted ? [AkaiAPC.DIM, C.GREY] : [AkaiAPC.LOW, AkaiAPC.ROW_COLORS[col]];
            }
        }
        pad(grid.select, col, rowLight);
        if (grid.mute !== null) {
            pad(grid.mute, col, !g ? off : muted ? [AkaiAPC.FULL, C.RED] : [AkaiAPC.DIM, C.WHITE]);
        }
    }

    // The sequencer's steps, with the step playing in white.
    const s = this.slot();
    const len = Math.round(engine.getValue(G, "seq" + s + "_len"));
    const running = engine.getValue(G, "seq") > 0 &&
        Math.round(engine.getValue(G, "seq_slot_playing")) + 1 === s;
    const at = running ? Math.round(engine.getValue(G, "seq_position")) : -1;
    for (let r = 0; r < 2; r++) {
        for (let col = 0; col < 8; col++) {
            const i = r * 8 + col;
            let l = off;
            if (i === at) {
                l = [AkaiAPC.FULL, C.WHITE];
            } else if (i < len && engine.getValue(G, "seq" + s + "_on_" + (i + 1)) > 0) {
                l = [AkaiAPC.FULL, C.LILAC];
            } else if (i < len && i % 4 === 0) {
                l = [AkaiAPC.DIM, C.WHITE];
            } else if (i < len) {
                l = [AkaiAPC.DIM, C.GREY];
            }
            pad(grid.seq + r, col, l);
        }
    }

    // The instrument's pads (mini).
    if (grid.pads !== null) {
        for (let r = 0; r < 2; r++) {
            for (let col = 0; col < 8; col++) {
                const n = this.note(grid.pads + r, col);
                pad(grid.pads + r, col, this.held[n] ? [AkaiAPC.FULL, C.WHITE] : [AkaiAPC.LOW, C.LILAC]);
            }
        }
    }

    // The buttons.
    const mode = g ? Math.round(engine.getValue(g, "pad_mode")) : -1;
    const playing = g && engine.getValue(this.grooveChannel(), "play") > 0;
    const sequencing = engine.getValue(G, "seq") > 0;
    const lit = {
        UP: false, DOWN: false, LEFT: false, RIGHT: false,
        VOLUME: this.target === "VOLUME", PAN: this.target === "PAN",
        SEND: this.target === "SEND", DEVICE: this.target === "DEVICE",
        STEPS: mode === 0, PLAY_PADS: mode === 1, GROOVES: mode === 2,
        ARP: engine.getValue(G, "arp") > 0,
        SCALE: engine.getValue(G, "scale_mode") > 0,
        PLAY: playing ? true : sequencing ? "blink" : false,
        SEQ: sequencing,
        REC: g && engine.getValue(g, "record") > 0 ? true : engine.getValue(G, "seq_rec") > 0 ? "blink" : false,
        STOP_ALL: false,
    };
    const buttons = Object.assign({}, this.m.track, this.m.scene);
    for (const n of Object.keys(buttons)) {
        const state = lit[buttons[n]];
        this.light(0x90, Number(n), state === "blink" ? AkaiAPC.LED_BLINK : state ? AkaiAPC.LED_ON : 0);
    }
};

var APCKey25mk2 = new AkaiAPC.Controller(AkaiAPC.KEY25);
var APCminimk2 = new AkaiAPC.Controller(AkaiAPC.MINI);

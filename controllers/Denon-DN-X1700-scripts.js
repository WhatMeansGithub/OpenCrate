// Denon DN-X1700 mixer: CUE lights and channel level meters for OpenCrate's
// controller mapping ("Denon DN-X1700.midi.xml").
// Copyright (C) 2026 the OpenCrate authors.
//
// This program is free software: you can redistribute it and/or modify it
// under the terms of the GNU General Public License as published by the Free
// Software Foundation, version 3. It comes with ABSOLUTELY NO WARRANTY; see
// https://www.gnu.org/licenses/gpl-3.0.html.
//
// Written from the MIDI tables in the owner's manual (docs/design/dn-x1700.md).

var DNX1700 = {};

// The mixer's receive format: CC on its MIDI input channel (1 by default);
// the CC number says light or dark, the value says which light.
DNX1700.STATUS = 0xB0;
DNX1700.LIGHT = 0x50;
DNX1700.DARK = 0x51;

// Mixer channels 1 to 4 show decks A to D. `meter` is the -40 segment; the 15
// level segments up to +10 follow it, and `peak` is its own light.
DNX1700.CHANNELS = [
    {group: "[Channel1]", cue: 0x45, meter: 0x01, peak: 0x10},
    {group: "[Channel2]", cue: 0x4B, meter: 0x11, peak: 0x20},
    {group: "[Channel3]", cue: 0x51, meter: 0x21, peak: 0x30},
    {group: "[Channel4]", cue: 0x57, meter: 0x31, peak: 0x40},
];
DNX1700.SEGMENTS = 15;

// What was last sent for each light, so only changes go out.
DNX1700.sent = {};

DNX1700.light = function(led, on) {
    if (DNX1700.sent[led] === on) {
        return;
    }
    DNX1700.sent[led] = on;
    midi.sendShortMsg(DNX1700.STATUS, on ? DNX1700.LIGHT : DNX1700.DARK, led);
};

DNX1700.init = function() {
    DNX1700.connections = {};
    DNX1700.CHANNELS.forEach(function(channel) {
        var group = channel.group;
        DNX1700.connections[group] = [
            engine.makeConnection(group, "pfl", function(value) {
                DNX1700.light(channel.cue, value > 0);
            }),
            // The level (0 to 1) is spread evenly over the segments.
            engine.makeConnection(group, "vu_meter", function(value) {
                var lit = Math.round(value * DNX1700.SEGMENTS);
                for (var i = 0; i < DNX1700.SEGMENTS; i++) {
                    DNX1700.light(channel.meter + i, i < lit);
                }
            }),
            engine.makeConnection(group, "peak_indicator", function(value) {
                DNX1700.light(channel.peak, value > 0);
            }),
        ];
        DNX1700.refresh(group);
    });
};

// Sends a channel's lights again, whatever was sent before.
DNX1700.refresh = function(group) {
    DNX1700.CHANNELS.forEach(function(channel) {
        if (channel.group !== group) {
            return;
        }
        delete DNX1700.sent[channel.cue];
        delete DNX1700.sent[channel.peak];
        for (var i = 0; i < DNX1700.SEGMENTS; i++) {
            delete DNX1700.sent[channel.meter + i];
        }
    });
    (DNX1700.connections[group] || []).forEach(function(connection) {
        connection.trigger();
    });
};

// A channel's MIDI layer button: 0x7F on, 0x00 off.
DNX1700.layer = function(_channel, _control, value, _status, group) {
    if (value > 0) {
        DNX1700.refresh(group);
        return;
    }
    // While the layer is off the knobs move unheard. When it comes back,
    // wait until they reach the app's value instead of jumping to theirs.
    var eq = "[EqualizerRack1_" + group + "_Effect1]";
    engine.softTakeoverIgnoreNextValue(group, "volume");
    ["parameter1", "parameter2", "parameter3"].forEach(function(key) {
        engine.softTakeoverIgnoreNextValue(eq, key);
    });
};

DNX1700.shutdown = function() {
    DNX1700.CHANNELS.forEach(function(channel) {
        DNX1700.light(channel.cue, false);
        DNX1700.light(channel.peak, false);
        for (var i = 0; i < DNX1700.SEGMENTS; i++) {
            DNX1700.light(channel.meter + i, false);
        }
    });
};

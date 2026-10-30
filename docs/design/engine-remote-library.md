# Engine Remote Library in OpenCrate (research, 2026-10-29)

Status: **a first version works** (2026-10-29: an SC6000 browses, searches, loads and plays OpenCrate's library; branch `engine-remote-library`, `crates/krate-remote`). Written for the developer.

What the first tests taught (all from the SC6000, Engine DJ 5.1.0 captures):
- The file in a `GetTrack` answer is nested twice (`1 { 1 { path, size } }`). Written one level up, the player skipped the download silently ("Track Download Failed") and made no file request. Decoding every captured message with the schema and comparing the re-encoded bytes found it; keep doing that when a message changes.
- Field 3 of the performance data is `beatData`, 7 the overview, 10 the coloured overview, 6 the main cue (a message `{1: adjusted, 3: default}`), not `trackData`.
- Track numbers over 65535 had been a suspect (OpenCrate's own ids are over 160000) and small steady numbers are used (`remote_ids`); that was not the cause, but Engine DJ's ids are small, so it stays.
- The version string in discovery (`OpenCrate 0.1.22` against Engine's `5.1.0.2acfe893c4`), the file server's headers and the 5 s idle close were not the cause either; the idle close and Engine DJ's headers stay.
- Covers at 256 px for hundreds of tracks stopped an AirPlay stream on the same Wi-Fi; 128 px covers, cached on disk, fixed it.

- Ratings changed on the player (5, 3, then 1 stars, capture 15) send nothing: the only `PutEvents` were the cue entry and the BPM / key pair when the player shut down. Ratings travel computer to player only.
- A player's empty hot cue / loop slot has position (start, end) -1; slot C of hot cues sometimes arrives with no position and only an opaque black colour. Loops are named "Loop N" and cues "Cue N" by the player.

Original status: research only, nothing is built. Written for the developer. Start
of the work is the legal check below (ROADMAP M11 says to report first), then
a read-only prototype.

## What it is

Engine OS 3.0+ players (SC6000 tested) can show and play the whole library of
a computer on the same network ("Engine Remote Library", also called Engine
Link here). The computer runs Engine DJ; the player asks to connect, the user
confirms a popup on the computer, and the player then browses, searches and
plays the computer's library, and sends back what is done on the player
(cues). Wanted: OpenCrate in the computer's role, so the library the players
browse is OpenCrate's own.

## What was observed

Three Wireshark captures of one SC6000 (192.168.178.70) and Engine DJ 5.1.0
(Mac, .60) on a home network, taken by the developer with devices they own.
They are not in the repository (they hold library metadata and an audio file).

**Everything is cleartext.** No TLS, no signatures. The only protection is the
popup on the computer.

1. **Discovery, UDP 11224.** The player broadcasts a 6-byte `"EAAS" 01 00` to
   255.255.255.255:11224 about every 2 s. The computer answers each from port
   11224 straight to the player with `"EAAS" 01 01`, a 16-byte id, its name
   (UTF-16BE, 4-byte length first), `grpc://<ip>:50010` (4-byte length first)
   and its Engine version string (UTF-16BE, "5.1.0.2acfe893c4").
2. **gRPC over HTTP/2 without TLS, TCP 50010** (the player is a grpc-c++ 1.60
   client). One long connection:
   - `networktrust.v1.NetworkTrustService/CreateTrust`: request `{1: player
     GUID, 3: "SC6000"}`; the computer answers (empty) only after the user
     confirmed. The player keeps its GUID across restarts.
   - `enginelibrary.v1.EngineLibraryService`
     - `GetLibrary` (empty request): the playlist tree, entries `{1: id, 2:
       name, 4: children..., 5: flag}`.
     - `GetTracks`: request `{3: page size, 4: {1: sort field, 2: direction},
       5: ...}`; the answer streams messages of track entries (`{1: {1: "<id>
       <library uuid>", 3: title, 4: artist, 5: album, 6: BPM (f64), 7: key,
       9: year, 10: genre, 12: label, 13: seconds, 16: {1: date added}}, 4:
       artwork PNG}`), 0.1-1.8 MB per message.
     - `SearchTracks`: `{2: text, 3: field list (01 02), 5: page size, 6:
       sort}`, answered like `GetTracks`, plus a call returning the lists to
       filter by (genres, artists, titles, BPMs, keys).
     - `GetTrack`: `{2: "<id> <library uuid>"}`; answer: file `{path in angle
       brackets, size}`, performance data (`3`, `7`, `10`: the same qCompress
       blobs Engine keeps in `PerformanceData`; `9`: BPM) and the track entry.
     - `EventStream`: server stream, open for the whole session; the
       computer pushes events (below).
     - `PutEvents`: the player sends changes; the answer is empty.
3. **Audio over HTTP/1.1, TCP 50020**: `GET /ping` (200, empty) and `GET
   /download/%3C<url-encoded absolute path>%3E` (`application/octet-stream`,
   user agent `EngineOS/1.0 DenonDJ`). The file is served as it is.

Events pushed on `EventStream` (each message `{1: {n: ...}}`):

| n | Meaning | Content |
|---|---|---|
| 3 | the library tree changed | empty; the player calls `GetLibrary` and `GetTracks` again |
| 4 | a playlist's contents changed | `{1: playlist id [, ids]}`; the player calls `GetTracks` again |
| 5 | a track's info changed | one track entry, as in `GetTracks` (a new title showed at once) |
| 6 | cues / loops / grid changed | `{1: {1: track id, 3: blob, 4: one entry per hot cue {1: slot, 2: {1: name, 2: position (f64), 3: colour bytes}}, 5: ...}}`, the same shape the player sends with `PutEvents` |

A cue edit on the player is two `PutEvents`: the track's performance data (the
whole new cue blob plus the per-slot entries), then its BPM and key. One pair
per edit; one last pair when the player is switched off.

Not yet seen: a track without artwork or analysis, the exact meaning of every
field, what the player does when the server answers with an error.

## Is it feasible

Technically yes, and smaller than the Rekordbox side of the project:

- **gRPC server:** `tonic` + `prost` with `.proto` files written from the
  captures (field numbers and types are known; names are ours).
- **HTTP file server:** a few lines (`hyper`); only files of library tracks,
  by their path in the library, never arbitrary paths.
- **UDP discovery:** listen on 11224, answer the broadcast.
- **Data:** OpenCrate already holds the library and writes the same
  qCompress blobs for Engine (`parsers::engine_dj::blobs`, `convert::
  engine_dj`), and Engine overview waveforms. The track list is OpenCrate's
  own database; artwork is read from the files (as the Engine export does).
- **Events:** OpenCrate knows when its library changes (edits, imports,
  analysis); each maps to one of the four events.
- **Cues made on the player** (`PutEvents`) go into OpenCrate's library as a
  version of the song's cues, like any other library's.
- **Size:** roughly new module `remote_library` in `krate-core` plus a
  `features/remote.rs` and a Settings page; the Rust side only.

What it needs from the developer: the SC6000 for tests, one more capture
(a track without artwork or analysis), and a decision about Engine DJ running
at the same time (the ports are the same, so only one can serve; OpenCrate
must detect that and say so).

Risks: Denon can change the protocol with any Engine OS update (a firmware
upgrade could break it); the player may check the version string or the
computer's name in the discovery answer (to test: identify honestly as
OpenCrate first); `PutEvents` has fields we haven't seen.

## Legal position (not legal advice; for the developer to decide)

The developer is in the EU (assumed: the Netherlands), so EU law is the
frame; the US is added because the project is public and open source. This is
a summary of the rules as I understand them, not a lawyer's opinion. A short
check by someone qualified is worth it before the first public release of the
feature.

- **What was done:** observing the network traffic between two devices the
  developer owns and one program they run (Engine DJ), to learn the message
  formats. No firmware, application or library was decompiled or copied.
- **EU, Software Directive 2009/24/EC:** Art. 5(3) lets a lawful user observe,
  study and test the functioning of a program to find the ideas and principles
  behind it, while doing what the program is meant to do; Art. 6 allows what
  is needed for **interoperability** of an independently created program; and
  Art. 8 makes contract terms (EULA bans on reverse engineering) void against
  those two. CJEU *SAS Institute v World Programming* (C-406/10, 2012): the
  functionality, programming language and data file formats of a program are
  not protected by copyright. A network protocol is an interface of this kind.
- **US:** DMCA §1201(f) allows circumvention-free reverse engineering for
  interoperability; nothing here circumvents a technical protection (the
  confirmation popup is an ordinary prompt, not copy protection), and the
  court decisions on interoperability (*Sega v. Accolade*, *Sony v. Connectix*)
  point the same way.
- **Our own implementation:** write the server from the captured interface
  only, in our own code; copy nothing from Denon / inMusic (no code, no
  firmware, no images, no strings beyond the interface's names, no libraries
  from the community projects unless their licence allows it; they are MIT and
  could be read for protocol facts only). The licence of the project (GPL-3.0)
  is not affected.
- **Names:** say "works with Engine DJ players" descriptively; don't use
  Denon / Engine DJ logos or present OpenCrate as theirs; announce the server
  with OpenCrate's own name.
- **Privacy and safety:** don't commit captures; serve only after the user
  confirmed a player, only to trusted player ids, only library tracks, only
  on the local network; keep a list of trusted players the user can clear.
- **Contracts:** if the developer ever accepted a Denon / inMusic developer
  agreement, check that it doesn't forbid this. Nothing in this work used one.
- **Practical risk:** not a legal one: the vendor can change or block the
  protocol, and a player could refuse an unknown server. Neither is a
  violation by OpenCrate.

## Proposed steps

1. Decide on the legal check (above) and that OpenCrate stays an independent
   implementation.
2. One more capture: a track without artwork or analysis, and the player
   after an Engine DJ crash / network drop.
3. Prototype, read-only, behind a setting that is off: discovery, trust
   (with a confirmation in the OpenCrate window), `GetLibrary`, `GetTracks`,
   `SearchTracks`, `GetTrack`, the file download, a quiet `EventStream`.
   Test with the SC6000.
4. Events (library changes), then `PutEvents` into OpenCrate's library.
5. Detect Engine DJ running (same ports), trusted-players list, manual,
   changelog.

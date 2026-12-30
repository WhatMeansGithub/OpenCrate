# OpenCrate user manual

OpenCrate (formerly Krate) is a DJ library manager for macOS and Windows. It reads your
**Rekordbox** and **Engine DJ** libraries, syncs playlists, cues and
beatgrids from Rekordbox to Engine DJ, and cleans up messy track info and
files so they work on every player.

> **Alpha version.** OpenCrate is early software. It backs up your libraries
> before every change, but please keep your own backups as well, and tell
> us about anything that looks wrong.

---

## Contents

1. [Installing](#installing)
2. [How OpenCrate keeps your library safe](#how-krate-keeps-your-library-safe)
3. [Getting started](#getting-started)
4. [Library: browsing your tracks](#library-browsing-your-tracks)
5. [Controllers: playing from DJ hardware](#controllers-playing-from-dj-hardware)
6. [Sync: Rekordbox to Engine DJ](#sync-rekordbox-to-engine-dj)
7. [Tidy: cleaning up your library](#tidy-cleaning-up-your-library)
8. [Convert: changing audio formats](#convert-changing-audio-formats)
9. [Player Preferences: settings on a USB stick](#player-preferences-settings-on-a-usb-stick)
10. [Remote library: players browse OpenCrate over the network](#remote-library-players-browse-opencrate-over-the-network)
11. [Backups: undoing changes](#backups-undoing-changes)
12. [Cloud backup](#cloud-backup)
13. [Settings](#settings)
14. [The status bar](#the-status-bar)
15. [Not in OpenCrate yet](#not-in-krate-yet)
16. [Reporting problems](#reporting-problems)

---

## Installing

Download the file for your computer from the
[releases page](https://github.com/WhatMeansGithub/OpenCrate-releases/releases):

| Your computer | File |
|---|---|
| Mac with Apple Silicon (M1 or newer) | `OpenCrate_…_aarch64.dmg` |
| Mac with an Intel processor | `OpenCrate_…_x64.dmg` |
| Windows | `OpenCrate_…_x64-setup.exe` |
| Linux, Ubuntu or Debian (experimental) | `OpenCrate_…_amd64.deb` |
| Linux, Fedora (experimental) | `OpenCrate-….x86_64.rpm` |

Not sure which Mac you have? Apple menu → **About This Mac**: "Chip: Apple
M…" means Apple Silicon, "Processor: Intel" means Intel.

These builds aren't signed yet, so the first launch needs one extra step:

- **macOS:** open the `.dmg` and drag **OpenCrate** into **Applications**. If
  macOS says OpenCrate can't be opened, go to **System Settings → Privacy &
  Security**, scroll down and click **Open Anyway**. (Or right-click OpenCrate
  in Applications → **Open**.) If macOS instead says OpenCrate "is damaged",
  open **Terminal** and run `xattr -cr /Applications/OpenCrate.app`, then open
  OpenCrate again.
- **Windows:** run the installer. If SmartScreen warns about an unknown
  app, click **More info → Run anyway**.

### Updating OpenCrate

OpenCrate updates itself. When a new version is out, a blue banner at the top
offers it: **Download update**, then **Restart and update**. Or choose
**Skip this version** or **Later**. **See what's new** in the banner shows
what changed in that version before you install it; the pop-up links to
the release on GitHub. After updating, a small banner says so, again with
**See what's new** (any time later: Settings → About → **What's new in
this version**). Updates are signed, and OpenCrate only
installs updates that come from OpenCrate's own releases. OpenCrate never restarts
by itself, and you can't restart while it's writing to a library. How OpenCrate
handles updates is set in [Settings](#settings).

(Keep OpenCrate in your Applications folder on a Mac; updates can't replace a
copy that's still on the disk image.)

---

## How OpenCrate keeps your library safe

- **Reading never changes anything.** OpenCrate reads your DJ libraries from a
  copy and never modifies them just by looking.
- **Backups before every write.** Before OpenCrate changes a DJ library
  (syncing, Tidy, restoring), it makes a backup and checks that the backup
  is complete. Before it changes an audio file's tags, it backs up that
  file's tags and artwork (or the whole file, see [Settings](#settings)).
- **Only while the DJ app is closed.** OpenCrate won't change Rekordbox's,
  Engine DJ's or Traktor's library while that app is open. The
  [status bar](#the-status-bar) shows when Rekordbox or Engine DJ is open.
- **Checked after writing.** After writing to a library, OpenCrate checks the
  database is intact and the values read back correctly. If not, it puts
  the backup back automatically.
- **It warns before quitting mid-task.** Closing the window or pressing
  Cmd+Q while a sync, backup, copy or other change is running asks first.
  Quitting from the Dock or logging out can't be stopped, so let OpenCrate
  finish before you do that.
- **Your music is never deleted or re-encoded.** OpenCrate only edits tags
  (title, artist, …); the audio itself is never touched.
- **Everything can be undone** from the [Backups](#backups-undoing-changes)
  tab.

---

## Getting started

The very first time you open OpenCrate (a new install with nothing in it), a
short **setup** walks you through ten choices. Each has a default or a
recommended pick already selected, every step can be left as it is, and **Skip
setup** closes it at any time:

1. **Your libraries:** *OpenCrate is my main library* (the recommended pick:
   changes in OpenCrate, Rekordbox and Engine DJ are passed on to each other,
   and Tidy works on everything without asking which library) or *Keep my DJ
   apps separate* (you sync by hand).
2. **Safety:** keep a copy of a file's **tags and artwork** before OpenCrate
   changes it (recommended), or the **whole file**.
3. **Cues and beatgrids:** whose to use when Rekordbox, Engine DJ and a stick
   differ for the same song.
4. **Analysis:** whether new songs are analysed by themselves, the BPM range,
   and how keys are shown (sharps, flats, Open Key or Camelot).
5. **Player:** one, two or four decks, whether the player is open at the start, and
   knobs or kill buttons for the EQ.
6. **Conversion:** the default format for **Convert to …**, and whether new
   songs are converted when they are added (off at first).
7. **Cloud backup:** none (as it starts), a folder, a cloud service or your
   own server, what to back up, and whether to do it automatically. A server's
   details are filled in later, in Settings → Cloud. See
   [Cloud backup](#cloud-backup).
8. **Theme:** light, dark, another look, or **Match OS theme**.
9. **Track list size:** how big the text and rows in the track list are,
   with a preview.
10. **Updates:** install them automatically, tell you, or don't check.

Everything you pick is a default you can change later in Settings. Settings →
General → **Run setup again** shows the same steps with your current choices.
Existing installs never get the setup by themselves.

Then OpenCrate looks for your libraries in their usual
places:

- **Rekordbox** (6 and 7): your Rekordbox library on this computer.
- **Engine DJ**: the `Engine Library` folder in your Music folder.
- **Traktor**: the `collection.nml` of your newest Traktor version, in
  Documents → Native Instruments.

Pick a library in the dropdown and click **Import** (later on, both are at the
top of the window). The libraries OpenCrate found are listed first. Below them
you can pick a **Rekordbox XML** export, a **Traktor collection** file or an
Engine Library folder somewhere else (for example on a USB drive).

**Traktor:** pick **Traktor collection**, or **Traktor collection file…** to
choose a `collection.nml` yourself (the file window opens in your Traktor
folder). Quit Traktor
first, or copy the file, so you read a finished one. OpenCrate brings in
the tracks with their title, artist, album, genre, label, comment, remixer,
rating, play count, BPM, key, beatgrid, cues, loops and your playlists and
folders. Traktor has no memory cues, so every cue without a pad number comes in as a
memory cue; its fade and load markers are skipped unless they are on a pad. Cue colours come in
when Traktor 4 saved them. OpenCrate reads the collection again by itself
when it has changed (after a sync into Traktor, or after you've used
Traktor and come back to OpenCrate). Importing never changes the file; only
[Syncing into Traktor](#syncing-into-traktor) does. Some MP3s (with a Lavc or Lavf header, as FFmpeg makes them) are timed 26 ms later by Traktor;
OpenCrate corrects for that when it plays them. Fade-in, fade-out and load
cues on a pad come in as hot cues named after their type.

You can import several libraries; pick one in the sidebar. Imported
libraries update themselves: every time OpenCrate starts, when you switch
back to OpenCrate's window, and after a sync, Tidy or restore, it re-reads
any library that changed.

Each time OpenCrate starts, it also looks for DJ libraries on this computer
that aren't in OpenCrate yet. If it finds one, a banner at the top offers to
add it (with several, tick the ones you want). **Not now** asks again next
time; tick **Don't ask again** to stop being asked about it. You can undo
that in Settings → General.

---

## Library: browsing your tracks

- The **sidebar** lists your imported libraries and their playlists and
  folders. The small number in front of a playlist is how many tracks it
  has. Click a playlist to show its tracks; click the library name for all
  tracks.
- **OpenCrate's own library** is always at the top of the sidebar, even
  before you import anything. It's where music comes in without Rekordbox
  or Engine DJ. Click the **+** on its row (or right-click it) for **New
  playlist…**, **New folder…**, **Add files…** (songs), **Add folder…**
  (everything inside, any depth) and **Add folder as playlist…** (also
  makes a playlist named after each folder). Right-click one of its
  playlists (or click its **+**) for **Add files here…** and **Add folder
  here…**, which put the music into that playlist (and into the library,
  if it isn't there yet), **Rename…** and **Delete playlist…**.
  You can also drag tracks from your Rekordbox or Engine DJ library onto
  one of its playlists (the track is copied into OpenCrate's library,
  without its cues and grid). Inside OpenCrate's library you can drag tracks onto its playlists,
  remove them from a playlist (**Remove from playlist**, ⌫) and drag them
  to reorder, as in your DJ libraries. To take a track out of OpenCrate
  altogether, select it in the library and press ⌫ (or right-click →
  **Remove from library**); OpenCrate asks first. It also leaves every
  OpenCrate playlist; the music file on your disk is never deleted.
  MP3, M4A, WAV, AIFF and FLAC files
  are added; title, artist, album, genre, year, length and bitrate are
  read from the file's tags (a file with unreadable tags still appears,
  named after the file). The files themselves are never changed or moved,
  and a song that's already in OpenCrate's library isn't added twice.
  Removing the library with **×** deletes only its list (tracks and
  playlists), not your music. Add music with the **+** menu (or a
  playlist's **+**), or drag files and folders in from Finder or Explorer
  (folders become playlists). Drop them on an OpenCrate playlist or on
  the OpenCrate library in the sidebar (the row lights up), or anywhere
  else to add them to the playlist that's open. Tracks in OpenCrate's
  library are **analysed in the background**, one at a time (the status
  bar shows "Analysing 3 of 12", with an **✕** to stop it after the
  track in progress; tracks left over stay unanalysed until you pick
  Analyze; Settings → Analysis can turn automatic analysis off): OpenCrate listens to each track and
  fills in its tempo, a beatgrid (one steady grid, with the bars
  marked) and its musical key (only where the file has no key of its
  own; a key from the file's tags is never replaced) and the small
  waveform shown behind its title in the track list. Right-click a
  track → **Analyze** to do it again. It's an estimate: check the grid
  in the player, and fix it there if it's off. The key is an estimate
  too: it matches Rekordbox's on about six tracks in ten, and when it
  differs it is often a fifth or a relative key away, so check it by
  ear.
  Tracks from your Rekordbox or Engine DJ library that you drag into an
  OpenCrate playlist are copied with their details, not their cues and
  grids. Sending OpenCrate's tracks on to Rekordbox, Engine DJ or a USB
  stick comes next.
- **Folders:** the folders on your computer (or an external drive) that your
  music is in, so you don't have to drag files in from Finder or Explorer.
  Click **+** next to **Folders** in the sidebar to add one or more. Click a
  folder to see what's in it: its folders first (double-click to open one),
  then its songs with their tags. The path above the list takes you back up,
  a click on a column header sorts, and the **search** box finds files and
  folders by name, in the folders inside too. A **✓** marks the songs that are
  already in OpenCrate's library.
  **Drag** songs or folders onto one of OpenCrate's own playlists, or select
  them and choose **Add to playlist** (above the list, or in the right-click
  menu; **New playlist…** makes one). A folder adds everything inside it.
  Songs that weren't in OpenCrate's library yet are added to it. Dropped on the
  OpenCrate library itself, songs are only added to the library, and a folder
  also becomes a playlist. Playlists of Rekordbox and Engine DJ don't take
  files from here. Double-click a song with a ✓ to play it; add other songs to
  OpenCrate first.
  The **×** (or right-click → **Remove from this list**) takes a folder off the
  list; the folder and its music stay on your disk, and songs you added stay
  in OpenCrate. A folder on a drive that isn't connected is shown in italics
  until the drive is back. Songs that are only in the cloud (iCloud, Dropbox)
  are listed without their tags, because reading them would download the file.
- **Devices:** a plugged-in USB stick with a Rekordbox export or an Engine
  DJ library shows under **Devices** in the sidebar, with its free space
  and an **⏏** button to eject it. Browse its libraries like any other.
  As in Rekordbox, a stick's two Rekordbox databases are listed
  separately: **Rekordbox OneLibrary** (read by newer players) and
  **Rekordbox Device Library** (the older format, read by CDJ-2000 style
  players), next to its **Engine DJ** library. They can differ (Rekordbox 7
  sometimes leaves playlists out of the older one), so you can see what
  each player will find. Sticks are read-only here (change
  your library on the computer, then export); to bring a stick's playlists
  into your library, see [Importing from a USB stick](#importing-from-a-usb-stick).
  A stick leaves the sidebar when it's ejected or unplugged.
  **Adding a stick's tracks to one of OpenCrate's own playlists** (drag
  them there, or Add to playlist) **copies their audio files** into your
  import folder (Settings → General → Music from USB sticks; by default an
  `OpenCrate` folder inside your Music folder), so they're still yours when
  the stick is unplugged. A file with the same name and size is reused, a
  different file with the same name is kept next to it, and nothing is
  overwritten. Tracks that are already on your computer are never copied or
  moved: they stay where they are.
- **Selecting tracks:** click a track to select it, **⌘-click** (Ctrl-click
  on Windows) to add or remove one, **Shift-click** to select everything
  between it and the last one you clicked, **⌘A** (Ctrl+A) to select
  every track in the list. Ratings keys, **Remove from
  playlist**, dragging onto a playlist and dragging to reorder work on all
  selected tracks.
- **Played tracks:** a track you've played in OpenCrate's player shows in
  green in the track list (amber in the Winamp theme), wherever it
  appears, until you quit OpenCrate.
- The **search** box filters by title, artist, album, genre, label and comment.
- Click a **column header** to sort. Drag a header to move its column,
  and drag a header's right edge to make the column wider or narrower
  (double-click the edge for the standard width). **Right-click the
  headers** to show or hide columns (a ✓ marks the ones shown; Title is
  always shown), or choose **Reset columns** to go back to the standard
  layout.
- **Rating:** click a star to rate a track (click the same star again to
  clear it), or select a track and press **1**–**5** (**0** clears). The
  rating is saved into the library you're viewing (backed up first;
  ratings you set quickly one after another are saved together), and
  that app must be closed. Your other libraries get it when you sync, or
  straight away if the library you're viewing is the **primary library**
  (Settings → Sync). In OpenCrate's own library the rating is kept in
  OpenCrate (no DJ app is involved, so nothing needs to be closed); it isn't
  passed on to Rekordbox or Engine DJ yet.
- **Playlists** (Rekordbox's own library and Engine DJ): hover over a
  library, folder or playlist in the sidebar and click **+** for **New
  playlist…** or **New folder…** (in a library or folder it goes inside;
  next to a playlist it goes right below it, in Rekordbox; Engine DJ adds
  it at the end). Right-click a playlist or folder to **Rename…** or
  **Delete…** it (its tracks stay in the collection). Drag tracks from the
  list onto a playlist to add them, or right-click a track and choose
  **Add to playlist ▸** (folders open as submenus; tracks a playlist
  already has aren't added twice). The first entry there, **New playlist from
  track…** (or **from N tracks…** with several selected), asks for a name and
  makes a new playlist in this library with those tracks in it; inside a playlist, right-click a track
  for **Remove from playlist**. Both work on all selected tracks. **Drag to reorganise:** drag a playlist
  or folder onto a playlist to put it right below, onto a folder to put
  it inside, or onto the library name to put it at the top; inside a
  playlist sorted by **#**, drag a track up or down to move it. **Delete**
  (or Backspace) removes the selected tracks from the playlist, or deletes
  the selected playlist in the sidebar, after asking; **⌘-Delete**
  (Ctrl-Delete on Windows) does it at once, as in Rekordbox (drop it in the empty space below the list to move it to the end). Changes are saved into that library
  (backed up first; the app must be closed), and into your other
  libraries too if it's the primary library (Settings → Sync). Edits
  show at once and are saved in the background, in order; if one can't be
  saved (e.g. the app is open), OpenCrate says so and puts the playlists back
  as they are in the library.
- **Editing a track's info:** click a track to select it, then click a text cell of it again (title, artist, album, genre, label, comment or year) to edit it right in the list: **Enter** saves, **Esc** cancels. Or right-click a track → **Edit info…** to
  change its title, artist, album, genre, label, remixer, year or comment.
  Select several tracks first to set a field on all of them at once; a field
  you don't touch keeps each track's own value ("Multiple values" shows
  where they differ). The change is written into the audio file's tags, into
  Engine DJ's library and (if Settings allow it) Rekordbox's for the tracks
  they have, and into OpenCrate's own library. Each file and library is
  backed up first, and **Backups** can undo it. Rekordbox and Engine DJ must
  be closed. Songs from a USB stick, a Rekordbox XML export or a Traktor collection can't be
  edited (they're copies): edit the song on this computer, then export again.
- **Your own tags:** right-click one or more tracks → **Tags ▸** to tick
  the tags they should have (a dash means only some of the selected songs
  have it), or **New tag…** to make one and put it on them. A tag belongs to
  the *song* (the audio file), so it shows in Rekordbox, Engine DJ and
  OpenCrate's own library alike, and stays when you read a library in again.
  Type **#tagname** in the search box to find the songs with a tag (spaces in
  a tag's name are written as `-`, and the start of a name is enough, so
  `#warm` finds "Warm up"). Rename or delete tags in **Settings → Tags**;
  deleting a tag never touches songs or files. The **Tags** column is hidden
  at first (right-click the headers). Tags live in OpenCrate only: they aren't
  written into Rekordbox, Engine DJ or the audio files. When OpenCrate itself
  converts or relinks a song (Convert, Tidy → Files → Moved files, and their undo), its
  tags follow the new file; if you move a file yourself outside OpenCrate, the
  tags stay with the old place. The **Edit info…** dialog also has a **Tags**
  row (chips with an ✕, and a box to add more); tag changes there are saved at
  once, not with the dialog's Save button.
- **Smart playlists:** right-click a library in the sidebar → **New smart
  playlist…**. A smart playlist is a set of rules that fills itself: pick
  **all** or **any** of the rules, then add rules such as *tag has Warm up*,
  *BPM between 120 and 126*, *key is compatible with 8A*, *rating at least 4
  stars*, *genre contains house*, *added in the last 30 days* or *is in
  playlist …*. "N songs match" updates while you edit, and genre, artist, album and
  label rules suggest the values your library has. The sidebar shows how many
  songs each smart playlist holds. It shows the songs of
  that library that match **right now** (a copy is never stored), marked with
  a ⚙ in the sidebar. Right-click it to edit the rules, rename or delete it
  (deleting only removes the rules). You can't drop songs into a smart
  playlist; to keep a fixed copy, select its songs and use **New playlist from
  selection**. Smart playlists live in OpenCrate only: they aren't written to
  Rekordbox or Engine DJ.
- **Format** shows the file type (MP3, AIFF, WAV, FLAC, …). **Bitrate**,
  **Label**, **Comment** and **Tags** are hidden at first; turn them on with a right-click on the
  headers.
- Drag the **sidebar's right edge** to make it wider or narrower; drag it
  far to the left, or click **‹** next to "Libraries", to hide it. Click
  the thin strip with **›** to bring it back. OpenCrate remembers the layout.
- A faint **waveform** behind each title shows the track's shape at a
  glance (from Rekordbox's or Engine DJ's own analysis; tracks that haven't
  been analysed show none).
- **Album art** has its own column at the left: the cover embedded in the
  audio file, read when the row comes into view (tracks without one show an
  empty square). Decks show the cover next to the track title; hover over
  it to see it bigger. Settings → Appearance → **Show album art** turns
  covers off everywhere.

### Playing tracks

Load a track into a deck at the bottom of the window by:

- **dragging** it from the track list onto a deck (its waveform or its
  controls),
- **right-clicking** it and choosing **Load to Deck A** or **Load to
  Deck B** (Deck B switches the player to two decks; with four decks also
  **Load to Deck C** and **D**), or
- **double-clicking** it (the first deck that isn't playing: A, then B, then
  C and D when they're shown).

If the deck is playing, OpenCrate asks before replacing its track. Playback
keeps going while you switch tabs.

Click **Player** (top left of the player area) to minimize it to one line,
and again to open it. Minimized, each loaded deck shows ▶ / ❚❚, its title,
the time and a thin overview of the track (click to jump; you can drop
tracks on it too); with nothing loaded the line stays empty. Settings →
Player & mixer chooses how the player starts and whether it minimizes on
other screens.

Choose the player at the top right of the player area:

- **1 deck:** the big waveform with all of the deck's controls in one row
  below (it wraps onto a second row in a narrow window).
- **2 decks:** both decks' waveforms stacked on top of each other (A above
  B, like Rekordbox). Below them, deck A, the mixer and deck B side by side.
  **Load selected** loads the track selected in the list into that deck.
- **4 decks:** two by two, **A** top left, **B** top right, **C** bottom
  left, **D** bottom right, with the mixer between them (channels A and B
  beside the top decks, C and D beside the bottom ones) and the crossfader
  and headphone knobs underneath. Each deck is complete in one block: its
  title, time and key, the whole-track overview, the scrolling waveform, one
  row of controls, and its sync and tempo column on the outer edge (see
  [Four decks](#four-decks)).

Switching to fewer decks while one that would be hidden is playing asks
first, then stops it.

Each deck has its own colour: **A** blue, **B** orange, **C** green and **D**
purple. Its letter, its waveform (the frame with 2 decks, the playhead with
4), its mixer channel and its end of the crossfader all carry it.

With 2 decks, deck A is mirrored: its buttons run from right to left, so
**CUE** and **▶** are next to the mixer on both sides. In a small window each
deck shows its tools a page at a time: **Tempo** (pitch bend, tempo, Master
Tempo, key) or **Loops** (memory cues, loops, quantize, beatgrid, cue list).
The switch between the two is at the outer edge of the deck.

**Performance** (next to the layout buttons) is performance mode: the player
moves to the top of the window with the library below it, the tab bar is
hidden (the search box stays) and the player can't be minimized. The
waveforms get taller where there's room. Press the button again to go back.
A **Settings** button (a gear in a small window) appears next to it, since
the tab bar is hidden; **Library** brings you back to performance mode.
It works with 1, 2 or 4 decks and is remembered. In a small window the
player scrolls rather than squeeze the library away.

### Four decks

Each deck's row of controls has **▶** and **CUE** next to the mixer, and
between them and the switch at the outer side, the **pads**. The switch picks
what the pads do (in a small window it's one button with a menu):

- **Cues** (the usual choice): hot cues A–H. A set one has its colour along
  the bottom.
- **Loop:** IN, OUT, RELOOP, ½, the auto loop, ×2 and **Q**.
- **Mem:** ◁ **MEMORY** ▷, the **CUES** list and **Q**.
- **Key:** pitch bend, **MT** (Master Tempo), key − / + and **KEY SYNC**.
- **Grid:** the beatgrid tools. Pick another to leave them.

When the tools don't fit beside ▶ and CUE, they get a row of their own in
place of the overview; ▶ and CUE don't move.

The column on the deck's outer edge has **SYNC**, the phase meter, the BPM,
the tempo change with the fader's range (click it for ±8, ±16 or ±50 %), an
upright **tempo fader** (down is faster, as on a deck; drag, scroll or use the
arrow keys, double-click for 0 %) and **MASTER**. **Load** next to the title
loads the track selected in the list. The waveform's zoom buttons appear when
the pointer is over it.

### Phrase tracker

With 2 or 4 decks, a strip above the decks shows each deck's beats on one
time line, in real time: the line in the middle is now, so what's to its
right is coming. Two decks that are beatmatched have ticks that line up.
Beats are faint, bar lines stronger, a tall mark in the deck's colour starts
a **phrase**, and every other phrase is lightly shaded.

Left of each lane is where the deck is in its phrase (**bar 5/16**). Right of
it, for the decks that aren't the tempo master, is how its phrase sits against
the master's: **✓** when the phrases start together, else for example **2 bars
early** or **3 beats late**. Use it to start a track on the master's phrase,
or to see that you're off. Phrases are counted from the beatgrid's first
downbeat (move it with **Beat 1 here** in the grid tools if they start in the
wrong place); a track without a beatgrid has an empty lane. Settings → Player
& mixer → **Phrase length** sets 4, 8, 16 (default) or 32 bars.

### On a deck

The descriptions below are of the controls with 1 or 2 decks; four decks have
the same ones in the places described above.

- **Waveform:** scrolls past the white playhead in the middle. Bar lines
  are bright, beats are short ticks. Hot cues show as coloured flags with
  their letter, memory cues as red triangles at the bottom, saved loops as
  shaded areas, the cue point as an orange triangle. The zoom control in
  its top right corner shows how many seconds are on screen; the
  magnifier with **+** zooms in, the one with **−** zooms out.
- **Scratching:** hold the waveform and drag. The track follows your hand
  like a record, forwards and backwards; let go and it plays on (if it was
  playing). A click without dragging jumps to that spot.
- **Overview:** the whole track below; click to jump.
- **CUE** works like on a CDJ: while playing, it jumps back to the cue
  point and stops. Stopped at the cue point, **hold** CUE to play from it;
  release to jump back. Press ▶ while holding CUE to keep playing. Stopped
  anywhere else, CUE sets the cue point there. A loaded track starts at its
  first memory cue; if it has none, where the sound starts (snapped to the
  nearest beat), like Rekordbox's auto cue.
- **▶ / ❚❚:** play and pause.
- **Hot cues A–H:** the thin bars at the top of each deck's controls (with
  4 decks, the pads). A
  bar lights in the cue's colour (with its name, if it has one and the deck
  is wide enough) when the track has that hot cue; click it to jump there and play. Click an empty
  bar to set that hot cue where the deck is. Right-click a hot cue to delete
  it, move it to where the deck is, change its colour, or name it.
- **◁ MEMORY ▷:** **MEMORY** stores a memory cue where the deck is (when
  stopped, that spot also becomes the cue point). If there's already a
  memory cue there, it goes to it instead of adding a second one. ◁ and ▷
  jump to the previous or next memory cue and make it the cue point.
  Parked on a memory cue, the button reads **DELETE** and removes it.
- **Loops (IN · OUT · RELOOP · ½ · 4 · ×2):** **IN** marks where a loop
  starts, **OUT** loops from there to where the deck is now (while looping,
  OUT moves the loop's end). **EXIT** leaves a playing loop and plays on;
  **RELOOP** goes back to its start and loops again. The number is the auto
  loop: click it to loop that many beats from here (click again to leave
  the loop); **½** and **×2** halve or double the playing loop, or pick a
  smaller or bigger auto loop (1/4 to 32 beats). The loop shows as a green
  area on the waveform and the overview (grey once you've left it). Loops
  stay seamless with Master Tempo on. Jumping somewhere outside the loop
  leaves it.
- **Q (quantize):** new hot cues, memory cues and loop points snap to the
  nearest beat, and jumping to a hot cue while playing keeps the beat (it
  lands as far past the cue as the deck was past its beat). OpenCrate
  remembers the setting.
- **CUES:** the track's cues and saved loops in time order (the number is
  how many it has): hot cues A–H, memory cues (**MEM**) and loops with
  their length. Click one to go there (stopped, it becomes the cue point; a
  loop starts looping). Type in the name field to name it (Enter saves,
  Esc cancels), click the colour square to change the colour, × deletes
  it. With 2 or 4 decks the list opens over the deck. **Save loop** keeps the deck's current loop with the track. Loops
  from Rekordbox show the hot cue pad they sit on (**A ⟳**), Engine's their
  loop pad (**L1**–**L8**). **Done** closes the list.
- **GRID:** beatgrid tools, shown instead of the mixing tools: **‹ ›** move
  the grid 1 ms earlier or later (**« »** 10 ms), **Beat 1 here** makes the
  playhead the first beat of a bar, and the tempo box sets the grid's BPM
  (type a value and press Enter, or use − / + for 0.01 BPM, **½** / **×2**).
  Changing the tempo makes the grid steady, keeping the beat nearest the
  playhead in place. Sync and the phase meter follow the edited grid.
  **Done** goes back to the mixing tools.
- **EDITED:** appears while a track's changed cues, loops or grid aren't
  in your DJ library yet (they're saved into it on their own; see
  [Saving cue and grid edits](#saving-cue-and-grid-edits)). Click it to go
  back to the library's own cues, loops or grid. On narrow
  decks it shows as **✎**.
- **Mixer channel:** with 1 deck a strip beside the deck. With 2 or 4 decks
  the mixer sits between the decks, with a channel for each: gain, EQ, the
  headphone button, level meter and volume fader.
  - **GAIN:** makes the track louder or quieter (up to 12 dB either way)
    before the volume fader, to even out loud and quiet tracks. Drag up or
    down, double-click to reset. It stays put when you load another track.
  - **Level meter:** how loud the deck is after gain and EQ. It moves even
    with the fader down, so you can match a track before bringing it in. The
    line holds the highest point it just reached; the red light at the top
    means a peak went over 0 dB, so turn the gain down.
  - **Peak in dB:** the number above the meter is the highest peak just
    played. 0 dB is full scale; over it the number turns red. With the EQ
    centred and no gain, a track never reads over 0. Settings → Player & mixer → **Level
    meters** turns it off.
  - **Limiter:** when the decks together would be too loud, OpenCrate turns
    the output down for a moment instead of letting it distort. On by
    default; Settings → Audio → **Limiter**.
  - **Volume fader:** drag it (hold Shift for fine steps), scroll, or use
    the arrow keys. Settings → Audio → **Volume faders** sets its curve:
    **Linear** (default), **Gradual** (quiet over most of the travel and
    rising steeply near the top, for long blends) or **Fast** (loud almost at
    once, for cutting in).
- **Crossfader** (2 or 4 decks): under the mixer, deck **A** (and **C**) on
  the left, **B** (and **D**) on the right. Moving it to one side fades the
  other side's decks out. Drag (hold Shift for fine steps), scroll or use the
  arrow keys; double-click puts it back in the middle. Switching to one deck
  puts it back in the middle too. Settings → Audio → **Crossfader** sets its
  curve:
  - **Smooth** (default): all decks at full level in the middle; the other
    side fades out gently as you move away.
  - **Constant power:** both sides a little lower in the middle (3 dB), so a
    blend of two tracks stays about equally loud all the way across.
  - **Linear:** an even fade, both sides at half level (6 dB down) in the
    middle.
  - **Sharp cut:** full level until right at the end, for scratching.
- **Headphones:** to listen to a deck before the room hears it, choose a
  second stereo output under Settings → Audio → **Headphones**. Each deck
  then has a headphone button (with 1 deck next to **CUES**, otherwise at the
  top of its mixer channel): lit, you hear that deck in the headphones,
  whatever its volume fader and the crossfader do. Under the mixer,
  **CUE·MIX** blends the headphones between the cued decks (left) and
  what the room hears (right), and **PHONES** sets their volume. The buttons
  and knobs are hidden while no headphone output is chosen.
- **External mixer:** with Settings → Audio → **External mixer**, each deck
  has its own output into a hardware mixer. The volume faders are greyed out
  and the crossfader and headphone controls hidden: use your mixer's. Gain
  and EQ in OpenCrate still work.
- **EQ:** the bands of the mixer chosen in Settings →
  Player & mixer: with 1 deck in a row, lows on the left; in the mixer
  stacked, highs at the top. As knobs: drag up or down (hold Shift
  for fine steps), or scroll; double-click puts a knob back in the centre.
  As kill buttons: a lit button cuts its band. Bands that fully kill on the
  real mixer go silent when turned all the way left; the others stop at the
  mixer's cut (for example −26 dB on Pioneer mixers). The ring lights blue
  while a band is cut and red while it's boosted.

Below that, the beatmatching tools:

- **SLOW / FAST (pitch bend):** hold to slow the deck down or speed it up
  by 4 %, to push it into time with the other deck.
- **Tempo fader:** drag the fader cap (or anywhere along the fader; hold
  Shift for fine steps), scroll, or use the arrow keys. It clicks into
  place at 0 %, where the green light above the middle comes on;
  double-click to go back to 0 %. The percentage shows underneath.
  **±8%** next to it switches the range (±8, ±16, ±50 %). The BPM in the
  deck's top row shows the tempo it plays at now.
- **MT (Master Tempo):** keylock. With it on, changing the tempo keeps the
  key; with it off, the key rises and falls with the tempo like a record.
- **Key:** the key the track sounds in now. **−** and **+** shift it by a
  semitone; click the shifted key to reset it. OpenCrate shows keys the way
  your library writes them (Am, 8A or 1m).

With 2 or 4 decks you also get:

- **SYNC:** match the master deck's tempo and lock onto its beats. The
  deck jumps onto the master's beat when it starts (or when you press SYNC
  while both play) and then stays locked. Its tempo fader follows the
  master. Nudging a synced deck moves it off the beat; sync keeps the
  offset you chose, useful when a beatgrid is slightly off. Tracks at half
  or double the tempo (70 against 140 BPM) sync too.
- **MASTER:** the deck that synced decks follow (lit orange). The first
  deck you load becomes the master; pressing SYNC with no master makes
  another loaded deck the master (a playing one first). Loading a new track
  into the master deck passes the master to another deck that's synced or
  playing (a playing one first), so that deck keeps its tempo, as on CDJs.
- **Phase meter** (the small bar next to MASTER): where this deck's beat
  falls against the master's. The dot sits in the middle (and turns green)
  when the beats line up; left means behind, right means ahead. It works
  without SYNC too, for beatmatching by hand.
- **KEY SYNC:** shifts the deck's key to fit the master's, either the same
  key or its relative major/minor (the same Camelot number), by the
  smallest step. It turns Master Tempo on.

Sync and the phase meter need a beatgrid on both tracks. With 2 or 4 decks,
the waveforms scroll at real time: two decks at the same BPM show their beats
the same distance apart, so you can see whether they line up.

Cue points and beatgrids come from the library the track belongs to, and
line up with the audio for both Rekordbox and Engine DJ libraries.

### Timecode vinyl and CDs (DVS)

A turntable or media player plays a **timecode** signal (a control record, a
control CD or a file) into an audio input of your computer, and an OpenCrate
deck follows it: its speed, direction and position. This is new: it has been
tried with a media player playing a timecode file, but not yet with vinyl or on
much hardware.

You need an audio interface or a mixer with a built-in one that can send the
player's signal to the computer. On a mixer, switch that channel's input to
the player, and set what the mixer sends to the computer to that channel's
line (or phono) input; many mixers call this **DVS** or **timecode**.

**Setting it up** (Settings → **DVS**):

1. Tick **Use timecode vinyl or CDs**. It is off to start with, and OpenCrate
   opens no audio input until you do. macOS asks whether OpenCrate may use the
   microphone: say yes (that is what macOS calls every audio input; nothing
   is recorded).
2. Choose the **Device** under Input. The **Buffer** sets the delay: smaller
   responds faster but can drop out on a busy computer.
3. For each deck choose its **Input channels** (deck A on 1 / 2, B on 3 / 4,
   C on 5 / 6 and D on 7 / 8 to start with; C and D are off until you tick
   them), the **Timecode** on your record or file, 33⅓ or 45
   rpm, **Line** or **Phono**, and the **Mode**.
4. Play the timecode and look at the deck's **signal scope** and readings. A
   good signal draws a round ring, the level is well above the mark on the
   meter, **Speed** follows the pitch fader and **Position** counts up. A flat
   line means one channel is missing; if it plays backwards while the player
   goes forwards, tick **Swap left and right**. Quiet signal: raise **Gain**.

With a hardware mixer, also set Settings → Audio → **External mixer**, so
each deck goes back to its own mixer channel.

**On the deck** a line shows what OpenCrate reads, and three modes:

- **Abs** (absolute): the deck plays where the needle is. Dropping the needle
  or seeking on the player jumps the deck there.
- **Rel** (relative): the deck follows speed and direction only, from where
  it is. A loop, or a hot cue or seek on the deck while the record turns,
  switches Abs to Rel; loading a track switches back. Settings → DVS →
  **Needle drop** can make a drop in this mode go to the cue point or the
  nearest hot cue.
- **Int** (internal): the record is ignored. The deck keeps its last steady
  speed and its own ▶ / ❚❚ works. Use it to change records or if the signal
  gives trouble.

Lifting the needle, or pausing the player, stops the deck. While DVS drives a
deck, its tempo fader, sync, pitch bend, Master Tempo, key shift and
scratching on the waveform have no effect. Near the end of a record the deck
goes internal and keeps playing (**Record end**); put the needle back near the
start to carry on. **Lead-in** is how much record comes before the track
starts: 0 for CDs and files, up to about 10 seconds can be handy on vinyl.
Switching DVS off leaves a playing deck playing.

**Testing with a media player, no control record needed:**

1. Settings → DVS → **Timecode WAV**: choose the timecode (for example Serato
   side A), then **Save timecode WAV…**.
2. Copy the file to a USB stick and load it on the player. Turn **off key
   lock (master tempo), sync and quantize**, and set the pitch to 0 %.
3. In OpenCrate choose the same timecode for the deck, **Lead-in** 0, load a
   track and press play on the player. The pitch fader changes the deck's
   speed, seeking on the player moves it, and pause stops it.

The file plays for as long as you saved it; the track follows it from its
start, so a 10-minute file covers a 10-minute track.

---

## Controllers: playing from DJ hardware

OpenCrate can be played from DJ controllers, mixers and players that send
MIDI, and from some USB HID controllers. It uses the mappings of the
[Mixxx](https://mixxx.org) project (a few hundred devices) and its own.
This is new and has been tried on little hardware (a Denon DN-X1700 mixer):
expect rough edges, and tell us what your device does.

**Turn it on** under Settings → **Controllers** → **Use DJ controllers**
(off by default). The status bar says when a device is connected. Connected
devices appear in the list, also when you plug them in later, with the
mapping each one runs. Pick another mapping in the
list beside a device, or **Off**. **Look again** reopens every device.

What a controller can do, depending on its mapping:

- play / pause, cue, hot cues (set, jump, delete), loops (in, out, reloop,
  auto loop, halve, double), beat jump;
- tempo fader and nudge, jog wheels and scratching, sync, master, keylock,
  key sync, quantize;
- channel faders, gain, EQ and EQ kills, crossfader, headphone cue, cue/mix
  and headphone volume (these need a headphone output under Settings →
  Audio);
- browse: move through playlists and tracks, open a playlist, and load the
  selected track into a deck;
- lights and level meters on the hardware follow the decks.

Good to know:

- **A controller never replaces the track of a playing deck.** Pause the
  deck first.
- Knobs and faders **pick up**: after you move something on screen (or a
  track load changes it), the hardware control does nothing until it reaches
  that position, so nothing jumps.
- With a four-band mixer model chosen, a controller's mid knob moves both
  mid bands.
- Decks C and D work too: when a controller loads one of them while fewer
  decks are shown, the player switches to four decks.
- Filter, effects, samplers, slip, reverse, loop roll and master volume
  don't do anything yet.
- A mapping for the **Denon DN-X1700** mixer (its four channels are decks A
  to D) is included and has been tried on the mixer.

**Assign a control yourself (MIDI learn):** under **Assign a control**,
choose the device and what the control should do, press **Learn**, then
press or turn the control on the hardware. It's saved as your own mapping
for that device, next to everything its mapping already did, and you can
delete it again under **Your own mappings**. This also works for a device
without any mapping.

---

## Sync: Rekordbox to Engine DJ

Sync copies your Rekordbox playlists, tracks, cue points, loops and
beatgrids into Engine DJ, so you can play the same library on Denon
gear.

Sync has two parts, switched at the top: **Libraries** (described here)
and **USB stick** (see below). Cue and grid edits from OpenCrate's player
don't need a sync: they're saved into your libraries on their own.

1. **From:** your Rekordbox library (or a Rekordbox XML export), your
   Traktor collection, or
   **OpenCrate**'s own library (its songs, playlists, and the cues, loops
   and grids each song uses). **To:** your Engine DJ library (or
   [Traktor](#syncing-into-traktor)). OpenCrate
   finds both automatically; use **Change…** to pick another location.
   From OpenCrate you can also choose **Rekordbox** as the target: songs
   Rekordbox doesn't have are added (with their tags and rating, not
   analysed: analyse them in Rekordbox for BPM, grid and waveform) and
   OpenCrate's playlists are merged in. **Merge** only adds; **Rewrite**
   makes Rekordbox's playlists match OpenCrate's exactly (playlists, folders
   and entries OpenCrate lacks are removed; songs stay). The cue options
   below don't apply, and the whole library is synced. Rekordbox
   must be closed. Playlist changes you make later reach Rekordbox by
   themselves (Settings → Sync → Passing changes on); with **Mirror
   deletions too** switched on there, playlists and folders you delete in
   OpenCrate are deleted in Rekordbox and Engine DJ as well.
2. **What:** the **full library**, or only the **playlists** you tick.
3. **Mode:**
   - **Merge** (recommended) adds what's missing and never removes anything
     from Engine DJ.
   - **Rewrite** makes Engine DJ's playlists match Rekordbox exactly:
     playlists and entries that aren't in Rekordbox are **removed**.
4. **Cues & beatgrids:**
   - **Cues:** hot cues, memory cues, or both. Engine DJ has no memory cues,
     so they go into free hot cue slots.
   - **Overwrite cues & beatgrids on tracks Engine already has:** off by
     default, so cue points you set in Engine DJ are kept and only empty
     slots are filled.
   - **Keep duplicate cues:** keep cues at the same position as an existing
     one.
   - **Lock beatgrids** so Engine DJ keeps your grids.
   Songs OpenCrate adds also get Engine DJ's overview waveform and count as
   analysed, so Engine DJ (and Denon players) don't analyse them again. Songs
   already in Engine DJ that lack one get it too; the preview says how many.
   The waveform is OpenCrate's own rendering, close to Engine DJ's.
5. Click **Preview changes**. OpenCrate lists exactly which tracks and
   playlists will be added, changed or removed. Nothing has been written
   yet.
6. The same button now says **Sync now**, in another colour: click it to write.
   Until you do, nothing is changed. Engine DJ must be closed.

Cue points line up exactly between the apps, including the small timing
difference Rekordbox and Engine DJ have with some MP3 files.

**Syncing again.** OpenCrate remembers what both libraries held after each
sync, so the next one knows what you changed where since then (track
info, ratings, cues, loops and beatgrids), and applies it without asking:

- Changed in **Rekordbox**: copied to Engine DJ, even in Merge mode (it's
  an edit, not a gap to fill). The track list says what changed, e.g.
  "info rating".
- Changed in **Engine DJ**: with **Two-way** ticked (the default when
  syncing from Rekordbox's library), copied back into Rekordbox: track
  info, ratings, hot cues, loops and beatgrids. Only the fields you changed
  are written; Rekordbox's memory cues and memory loops stay. Engine DJ's
  loops become hot loops on the same pad in Rekordbox (a loop on a pad
  that already holds a hot cue becomes a memory loop there). Rekordbox is
  backed up first and must be closed.
- **Playlists** made or changed in **Engine DJ** (with Two-way): new
  playlists and folders are created in Rekordbox with Engine DJ's tracks
  in its order; tracks added or moved in Engine DJ are added or moved in
  Rekordbox (tracks you removed in Engine DJ stay in Rekordbox); a
  playlist renamed in Engine DJ is renamed in Rekordbox. Tracks that
  aren't in Rekordbox's collection are left out. A playlist changed in
  both apps keeps Rekordbox's version; one deleted in Engine DJ isn't
  deleted in Rekordbox.
- Changed in **both**: the newest change wins (each app records when it
  last edited a track). When an app doesn't say, or if you chose **Ask
  me** in Settings → Sync, the track is listed under **Changed in both
  libraries**: pick **Copy Rekordbox's** or **Leave Engine DJ's**, and the
  preview updates. Undecided ones aren't written and come up again next
  time.
- Cues or loops **removed** in one app stay in the other.
- **Moved copies:** a track at a different path in the other library (for
  example on a stick) is recognised as the same song when exactly one song
  fits (same size, length, artist and title). **Probably the same track,
  moved** lists the ones where several fit; they're not linked. To repair
  files that moved on this computer, use Tidy → Files → Moved files.

The first sync between two libraries works as before; remembering starts
from there.

**Undoing a sync.** **Recent syncs** (on the Sync screen before you
preview) lists the last syncs and which libraries each one wrote.
**Undo this sync** on the most recent one (also shown right after a sync)
puts every library it wrote, Engine DJ and with two-way Rekordbox too,
back exactly as it was before, and OpenCrate's memory with it. The apps must
be closed. Changes made in them since that sync are undone too; their
current state is backed up first, so you can go back from Backups.

**Album art (Engine DJ):** tracks get the cover embedded in their audio
file, stored the way Engine DJ stores it, so it shows in Engine DJ and on
Denon players. Tracks already in Engine DJ without a cover get it with the
next sync; covers Engine DJ already has stay.

### Syncing into Traktor

> **New.** Synced playlists have been checked in Traktor Pro 4; cues and
> beatgrids haven't been checked there as thoroughly. Try it on a copy of your
> collection first.

**To:** **Traktor** writes into Traktor's `collection.nml` (found in
Documents → Native Instruments → Traktor, newest version; **Change…** picks
another file, for example a copy). **From** can be OpenCrate, Rekordbox, a
Rekordbox XML export or Engine DJ. (A Traktor collection can also be the
**From** side, into Engine DJ, with its cues, loops and grids.) **Quit Traktor first:** it saves its
collection when it closes and would undo the sync, so OpenCrate won't write
while it's open.

- **What** and **Mode** work as above. **Merge** adds the songs, playlists
  and folders Traktor lacks. **Rewrite** also removes playlists, folders and
  playlist entries the source doesn't have (with the full library; with
  ticked playlists, only those are made to match). Traktor's smart lists,
  loops, recordings and Preparation lists stay.
- Songs stay in the collection unless you tick **Also remove songs the source
  doesn't have** (Rewrite of the full library only). Those songs leave
  Traktor's collection, with their cues and grids there; your music files are
  never deleted, and songs in the loops, recordings and Preparation lists
  stay. The preview lists them and OpenCrate asks once more before removing
  them. This includes songs only Traktor had, such as its demo tracks.
- **Songs added** to the collection come with their tags, rating, key, cues,
  loops and beatgrid. Traktor analyses them (waveform) itself. Your audio
  files aren't touched.
- **Songs Traktor already has** get only what they lack: empty tags and
  rating, cues and loops on free pads, and a beatgrid if there's none. Two
  options replace instead: **Overwrite cues & beatgrids** and **Overwrite
  track info & ratings** (an empty value never replaces one Traktor has).
- Traktor's fade-in, fade-out and load markers are never changed, nor the
  beatgrid of a song locked in Traktor.
- Traktor has eight pads for cues and loops together. A hot cue whose pad is
  taken moves to a free one; if none is free it's left out and listed under
  **Skipped**.
- Not copied: cue colours, beatgrids whose tempo changes, artwork and
  OpenCrate's tags.
- MP3s with a Lavc or Lavf header are written 26 ms later, which is where
  Traktor hears them.

A verified backup of `collection.nml` is made before writing; **Undo this
sync** and [Backups](#backups-undoing-changes) put it back.

### Exporting to a USB stick

**Sync → USB stick → Export to stick** copies playlists from OpenCrate's
own library (the default; pick **Rekordbox** above the list to use
Rekordbox's library on this computer instead) to a stick, with the music, cues, loops and
beatgrids, for **Rekordbox** (Pioneer players: both of Rekordbox's stick
formats, for older players such as the CDJ-2000NXS2 and XDJ-XZ and newer
ones such as the CDJ-3000X, XDJ-AZ and OPUS-QUAD) and/or **Engine DJ**
(Denon players).

1. Tick the playlists on the left (a ticked folder takes all its
   playlists), or **All playlists** above the list. The bar at the bottom shows how many and roughly how much
   music that is, in orange if it won't fit on the stick.
2. Choose the stick in **Drives** on the right (each shows its free space;
   **↻** looks for drives again).
3. Tick **Rekordbox**, **Engine DJ** or both. A stick without an Engine
   DJ library gets a new, empty one when you export (so a completely fresh
   stick works, also on a computer without Engine DJ). If you'd rather let
   Engine DJ set the library up, plug the stick in with Engine DJ open once
   first. With Engine DJ ticked, **Player preferences (Engine DJ)** below
   chooses what the stick's player settings (its `user.profile`) do:
   **Keep the stick's own** (the default: an export never changes them) or
   **Use "<name>" from this computer**, which puts that profile's settings on
   the stick (the stick's own file is backed up first, and Engine DJ must be
   closed).
4. **Preview** shows how many playlists and tracks go on the stick, and
   tracks left out (for example files missing on the computer). A track
   Rekordbox hasn't analysed, or whose beatgrid you've changed since,
   still goes on the stick: OpenCrate makes its waveform and grid from the
   audio and the grid. Nothing is written yet: the button then changes to **Export to *stick***.
5. **Export to *stick*** (Engine DJ must be closed for an Engine export).
   The bar at the bottom shows how far it is in percent, the track just
   written (copied, or already on the stick) and the playlists it's in,
   the transfer speed, how much has been written and the time left.
6. Click **⏏** next to the stick and unplug it once OpenCrate says it's
   ejected.

   When exporting from OpenCrate, the Preview also warns about songs in the
   playlists that haven't been analysed yet (they'd go on the stick without a
   beatgrid) and offers **Analyse now**. By default **Export** analyses them
   first and waits; Settings → Sync → *Wait for analysis before exporting to a
   stick* turns that off.

The stick always gets your library as it is on this computer, marked
as your Rekordbox library's: Rekordbox recognises the tracks as its own,
and each track and playlist keeps its number from the last export, so the
players' history stays right. For Engine DJ, songs it already has on the
stick (from its own export, or its import of the Rekordbox export) are
reused, not added twice; the preview counts only new ones. Each music
file is copied once and used by both formats; a file already on the stick
is only copied again if it changed on your computer since (for example
after Tidy fixed its tags). If a track's artist or album changed, it gets
a new folder on the stick and the old copy stays there. For Rekordbox,
playlists already on the stick that your library also has are exported
again, so they stay (also when the stick keeps them in other folders);
ones your library doesn't have leave the stick's Rekordbox list (the
preview names them; their music stays on the stick). A playlist the stick
keeps can also hold songs that aren't in your library any more (removed
from it, or only ever on the stick): the preview says which playlists and
how many, and the export waits until you tick **Remove them from the
stick's playlists** (to keep them, import those playlists from the stick
first, then export again). For Engine DJ,
playlists and tracks are added, and nothing on the stick is removed. Each
database is backed up before it's written, and your players' settings on
the stick are left alone. Exporting is never done automatically. For now
it works from Rekordbox's own library (not Engine DJ or an XML export). Exporting **All playlists** checks every playlist and track on the stick
again and takes a while; to update a few playlists, tick just those.

### Importing libraries on this computer into OpenCrate

**Sync → Libraries**: choose **OpenCrate** under *To*. *From* then lists the
libraries found on this computer (Rekordbox, Engine DJ); tick one or both. With
one library you can import the full library or just some playlists; with
several, the whole of each comes in. **Preview changes**, then the same button, now **Import into
OpenCrate**. This is a one-time import by hand, and it only adds: songs
OpenCrate doesn't have yet, and playlists (playlists OpenCrate already has get
only the songs they lack). Nothing in OpenCrate is removed and the other
libraries are only read.

**Audio files are never copied or moved** by this import: the songs point at
the files where they already are. (Only music from USB sticks is copied, into
the import folder, because it would vanish with the stick.)

OpenCrate **always keeps every library's cues, loops, grids and info for each
song**, so you can switch between Rekordbox's and Engine DJ's later (see
*Choosing a song's cues and grid*). The import screen asks three things:

- **Which cues, loops and beatgrids does a song play with?** *The ones I prefer
  in Settings* (the default) uses your Settings → General → Cues, grids and track
  info; *Don't pick any* leaves songs with OpenCrate's own until you choose. Songs
  that already have a pick keep it, unless you tick *Also change songs that
  already have a pick*. Songs you edited in OpenCrate's player keep their edits.
- **Fill in blank tempo, key and ratings** (on): only empty ones, never
  overwritten. The first library you tick fills first.
- **Also import Rekordbox's built-in sampler sounds** (on; Rekordbox only):
  Rekordbox keeps its own sampler sounds in its collection (its *Sampler*
  folder); untick to skip them.

Songs that use another library's grid aren't analysed by OpenCrate.

### Importing from a USB stick

**Sync → USB stick → Import from stick** brings a stick's playlists (for
example ones made on another computer or on the players) into Rekordbox's
or Engine DJ's library on this computer.

1. Choose the stick in **Drives**. All of its libraries (Rekordbox
   OneLibrary, Rekordbox Device Library, Engine DJ) are ticked at the top
   of the playlist list; untick one to leave it out. They are read
   together: the same song in two libraries counts once, and a playlist
   that only some libraries have is marked with their names.
2. Under the list, **Songs on the stick** says how many songs there are,
   how many OpenCrate has already, how many are new but already on this
   computer (they stay where they are) and how many have to be copied (and
   how much space that takes). Songs are recognised by their audio (the
   same file size and length, else the same artist, title and length), not
   by file names, which players shorten. If the stick holds some songs more
   than once (repeated exports can leave copies), a warning lists them;
   each is imported once and the copies are left on the stick.
3. Tick the playlists to import (or **All playlists**), and choose the library to **Import
   into**.
4. **Preview** lists each playlist: **new** (with how many tracks), **+N
   tracks** for one your library has already, or **up to date**, and
   tracks your library doesn't have.
5. **Import into *library*** (that app must be closed).

Playlists from the stick's libraries are matched to the songs already in
your library, by the same rules. **Into OpenCrate's own
library**, tracks only the stick has are **copied from the stick into your
import folder** (Settings → General → Music from USB sticks) and added, so
you get the playlists *and* the audio; a song a library on this computer
already has is used where it is and not copied. Into Rekordbox's or Engine DJ's library nothing is copied from
the stick, and tracks that library doesn't have are left out. A playlist your
library has already (also in another folder, e.g. "Imported Playlists")
gets only the tracks it lacks; new ones are created in the folder of the
same name, or at the same place as on the stick. Nothing is removed. The
library is backed up first, and if it's your primary library, your other
libraries get the playlists too. Importing is never done automatically.

**Cues, loops, beatgrids and track info.** Rekordbox, Engine DJ and every
stick library can each hold their own cues, loops and beatgrid for the same
song. When you import into OpenCrate, it **keeps every one of them** next to
the song, remembered with where it came from (for example "TEILE STICK ·
OneLibrary" or "Engine DJ (this computer)"); nothing is replaced or thrown
away. Which one OpenCrate uses comes from your choices in **Settings →
General → Cues, grids and track info**: Rekordbox's, Engine DJ's or none for
cues and loops; Rekordbox's, Engine DJ's or OpenCrate's own analysis for the
beatgrid; and whether the stick's version or the one on this computer wins
when a song has both. The choice is made only for songs that don't have one
yet, so it never overrides one you made. After changing those settings, press **Update cues and grids only** (next to Preview, when importing into OpenCrate) to apply them to songs OpenCrate already has; it applies your settings to every matching song **in the playlists you ticked** (all songs if none are ticked), replacing earlier choices, including songs you had OpenCrate analyse. It imports no playlists and copies no files. A song that uses Rekordbox's or Engine DJ's grid isn't analysed automatically. If you choose **Analyze** on such a song yourself, OpenCrate analyses it and uses its own grid (the other grid is still kept). An import won't take that back, but **Update cues and grids only** does. Only data that belongs to the very
same song is kept; Engine DJ's positions are shifted to match Rekordbox's
timeline, and an MP3 that can't be measured is left out and reported.

### Choosing a song's cues and grid

For a song in OpenCrate's own library, right-click → **Cues & grid versions…**
shows every version OpenCrate holds: OpenCrate's own, Rekordbox's, Engine
DJ's, and each stick's (with a summary such as "3 hot cues · 1 loop" or "128.00
BPM · first beat at 0.240 s"). Pick one for the cues and loops and one for the
beatgrid; it applies at once and you can switch back any time. Nothing is
deleted. If you edited the song's cues or grid in OpenCrate's player, those
edits come before any library's version; choosing a library's version asks
first and forgets those edits. The track info (tempo, key, rating) of each
library is listed to look at.

**Several songs at once.** Select tracks (for example everything in a
playlist: click the list, then ⌘A / Ctrl+A) and right-click → **Cues & grid
versions…**. Choose, separately for cues and loops and for the beatgrid, to use
Rekordbox's, Engine DJ's or OpenCrate's own, and whose copy wins when a song has
both a stick's and this computer's. Each choice shows how many of the songs have
that version; songs without it stay as they are. Songs you edited in the player
are left alone unless you tick the box that lets their edits be forgotten.

**Which one is in use** shows in the **Cues/Grid** column of the track list
(right-click the column headers to show or hide it): **RB** for Rekordbox's,
**EDJ** for Engine DJ's, **OC** for OpenCrate's own. One tag means the cues and
the grid come from the same place, two ("RB/OC") mean cues/grid. Hover a cell
for the full name, such as the stick it comes from.

### Merging duplicate songs

Right-click → **Merge duplicate songs…** lists songs OpenCrate's own library
holds more than once (for example the same song added from two sticks).
Songs that are the very same file are ticked; ones with the same artist and
title but clearly different files are not, so you can look first. For each,
the radio button marks the copy to keep (by default one whose file is there,
then the one in most playlists). Merging puts the kept song in every playlist
the copies were in, keeps every version of their cues and grids, and removes
the other tracks from OpenCrate's library. **Audio files are never deleted or
moved.** Settings → General → Cues, grids and track info says whose cues and
grid a merged song uses.

### Saving cue and grid edits

Hot cues, memory cues, saved loops and beatgrids you change in OpenCrate's
player are saved into your DJ library on their own, a moment after your
last change, like ratings: into the library the track is from (and your
other libraries too if it's the **primary library**, Settings → Sync),
backed up first. If that app is open, the edits wait and are saved when
you close it (or when OpenCrate next starts); the status bar says so. While
an edit isn't in your DJ library yet, the deck shows **EDITED**: click it
to go back to the library's own cues, loops or grid instead. To undo a
saved edit, restore the library from **Backups**.

Tracks a library doesn't have, and tracks Engine DJ hasn't analysed yet,
can't take the edits there: they stay **EDITED** in OpenCrate (load the track
in Engine DJ once, or sync it, and they follow).

**Engine DJ:** OpenCrate's hot cues replace Engine's for those tracks, and the
beatgrid replaces Engine's. Memory cues stay in OpenCrate (Engine DJ has
none). Loops saved in OpenCrate replace Engine's, on its 8 loop pads (a loop
keeps its pad, the others fill free pads in time order); if you didn't
change a track's loops, Engine's stay.

**Rekordbox:** OpenCrate's hot cues and memory cues replace Rekordbox's for
those tracks. Loops saved in OpenCrate replace Rekordbox's: a hot loop keeps
its pad unless a hot cue now sits there, other loops become memory loops.
If you didn't change a track's loops, Rekordbox's stay, except a hot loop
on a pad that now holds a OpenCrate hot cue. The beatgrid replaces
Rekordbox's, in the track's analysis files, the same way Rekordbox saves
a grid you move yourself; those files are backed up with the library and
restored with it. A track Rekordbox hasn't analysed yet can't take a grid
(it stays EDITED). Rekordbox has a fixed set of cue colours: OpenCrate's hot
cue colours are all among them, and any other colour gets the nearest
Rekordbox colour. If
your library uses Cloud Library Sync, OpenCrate says so: Rekordbox then sends
the saved cues to your other computers when it next syncs.

---

## Tidy: cleaning up your library

Tidy finds and fixes problems in track info and files: broken characters,
spam in comments, "ALL CAPS" titles, files that crash imports on players,
and so on. You always see every change before anything is written.

**Library** chooses which tracks to check: **OpenCrate library** (the
default: every song in OpenCrate's library once, wherever it came from) or
**DJ app library…** (one Rekordbox or Engine DJ library on this computer).
With OpenCrate's library, fixes are written into the audio files, into the
other libraries ticked below, and into OpenCrate's own library, and Undo
(in Backups) puts all of them back. **Changes go to** shows where fixes are
written:

- **Audio files** – always. Each file is backed up before it's changed.
- **Rekordbox** – if ticked, the fixes go straight into Rekordbox's library
  too (backed up first; Rekordbox must be closed). If unticked, Rekordbox
  only sees the changes after you select the tracks there and choose
  **Reload Tag**.
- **Engine DJ** – if ticked, Engine DJ's library is kept in step (backed
  up first; Engine DJ must be closed).

**When everything is kept in step** (Settings → Sync → *Keep everything in
step* is on, and Rekordbox and Engine DJ are both ticked under **Changes go
to** in Settings → Tidy & backups), Tidy hides the library choice and the
tick boxes: it always works on OpenCrate's whole library and a single line
says that changes go everywhere. If you untick one of them, or switch the
mirroring off, the choices come back.

If you change a track in Rekordbox or Engine DJ after Tidy showed its
preview, OpenCrate notices when you apply: those changes are left out (and
listed), so Tidy never overwrites an edit you made in the meantime. Scan
again to see the current values.

Tidy's tools are listed on the left, in three groups, each with a short line
saying what it does (drag the list's edge to make it wider or narrower):

- **Tags**: [Smart fixes](#smart-fixes), Genres & artists
  ([Genres and Artists](#genres-and-artists); switch between the two with the
  buttons above the list) and **Find tags online** ([Tag lookup](#tag-lookup)).
- **Files**: [Health](#health), [Duplicates](#duplicate-files),
  [Moved files](#moved-files) and [Artwork](#artwork).
- **USB stick**: **Check USB stick** ([USB stick](#usb-stick)).

Tidy works on libraries on this computer. It doesn't change Rekordbox XML
exports (they can be out of date) or USB sticks (those are exported
copies: fix the library on your computer, then export again). USB sticks
have their own check, see [USB stick](#usb-stick).

### Smart fixes

A checklist of fixes that run together:

| Fix | What it does |
|---|---|
| Repair broken characters | `CafÃ©` → `Café`, and removes invisible characters such as hidden direction marks |
| Decode web characters | `&amp;` → `&`, `&#39;` → `'` |
| Remove promotional text | "Free Download", "OUT NOW", "[Promo]" and similar |
| Remove web addresses | URLs, domains and e-mail addresses. For comments you choose: **clear the whole comment** (such comments are nearly always ads) or **remove only the address** |
| Replace characters with spaces | e.g. `Artist_Name_Track` → `Artist Name Track`; pick which characters |
| Remove track numbers from titles | `01 - Title` → `Title`; real titles like "5 Minutes Late" are left alone |
| Split artist out of the title | for tracks with no artist: `Artist - Title` becomes artist + title; for tracks with one, a title starting with that same artist loses it (`Cristina Lazic - Jumpin'` → `Jumpin'`) |
| Remove the label from titles | `Jumpin' (Original Mix) - Bamboleo` → `Jumpin' (Original Mix)`, when the end matches the track's label or the label in its album (`Cabeza EP - Bamboleo Records`) |
| Put mix names in parentheses | `Track - Original Mix` → `Track (Original Mix)` |
| Fill in the remixer | from titles like `Track (Someone Remix)` |
| Fix ALL CAPS / all lowercase | Title Case for titles, artists and albums written entirely in capitals or lowercase |
| Tidy spacing | double spaces, spaces at the ends, stray separators |
| Repair broken dates | dates in a file's tags that apps can't read, such as a year written `25-08-2017`: Rekordbox shows the year as 25, and OpenCrate can't read the file's artwork or change its tags. The file and your libraries get the year it contains (2017); the preview shows what the file says. Only MP3, WAV and AIFF files have this kind of date |

1. Tick the fixes you want and click **Scan with … fixes**.
2. The list on the right shows every change (before → after). Click a fix
   on the left to show only its changes; use the search box to find tracks.
   Untick any change you don't want.
3. Ticking or unticking a fix updates the list by itself; changes you
   unticked stay unticked.
4. Click **Apply selected**. While it writes you can click **Stop** (files
   already changed stay changed) or **Stop and undo** (everything changed
   so far is restored).

If Rekordbox isn't being written to, a yellow banner lists tracks whose
files are fixed but Rekordbox doesn't show it yet, and in which playlists
to find them. Click **Write into Rekordbox now**, or save a playlist to
import into Rekordbox (File › Import › Import Playlist), select all its
tracks and choose **Reload Tag**.

### Genres and Artists

All genres (or artists) with how many tracks use each. Select one or more,
type a new name and click **Preview** to rename or merge them (e.g.
"Deep house", "Deep-House" → "Deep House"). Leave the name empty to remove
it from those tracks.

### Artwork

Finds and fixes cover art. By default it works on **OpenCrate's own library** (every song once,
whichever app it came from); you can instead choose a Rekordbox or Engine DJ
library on this computer (not Rekordbox XML, not USB sticks),
and you see everything before anything is written.

The Artwork tab has three parts, chosen with the strip along the top:
**Missing covers**, **Shrink covers** and **Undo**. Each has its own list and
its own main button (highlighted); a number on the part shows how many items
it has. Switching between them doesn't lose your results.

**Missing covers.** Click **Find covers**: OpenCrate lists tracks whose audio file has no cover
picture and, in the same step, searches for one online by artist and title.
(**Just list them** only lists the tracks; **Look up online** then searches.) For searching, the
text is cleaned the same way Smart fixes cleans it: promo text, web
addresses, track numbers, mix names and "feat." parts are ignored. Each
candidate image is shown with a badge:

- **Exact** (ticked for you): artist and title agree with the track,
  ignoring capitals, accents and "&".
- **Maybe** (not ticked): a different mix (including a plain title against a
  named mix), extra artists, or the track has no artist to compare. Look at
  the picture and tick it if it's right.

The list is one scrollable list, in review order: **Maybe** first (the ones
that need your eye), then **Exact**, then tracks where nothing was found.
You can also sort alphabetically or by date added, ascending or descending.
Results appear as the search goes, so you can start reviewing before it
finishes, and **Stop** keeps what was found so far.

Only the cover is ever changed: titles, artists and other tags are never
touched. Tick **Also tick uncertain (Maybe) matches** to have those ticked
for you too (you can still untick any row); Maybe rows stay at the top of the
list. Click a row to see its cover large in the panel beside the list, with
the other options under it. **Search for…** lets you look up a different
artist and title for one track, for example the original of a bootleg, and
use that cover while your own title stays as it is.

When the track has an album tag, results from that album are listed first,
because the same song can be on a single, an album and a compilation, each
with its own cover.

Covers are shrunk to at most 800 pixels as a baseline JPEG (the kind every
player can read) and embedded as the front cover. Other pictures in the file
are kept; for M4A files all covers are replaced. Each file is backed up
first (tags and artwork, or the whole file, as set in
[Settings](#settings)), and every change can be undone: the file goes back
byte for byte.

Engine DJ's library is updated too when **Keep Engine DJ's library in step**
is on (Engine DJ must be closed). Rekordbox's own artwork is not written:
select the changed tracks in Rekordbox and choose **Reload Tag** (one action
for a whole selection) to show the new cover. **Save playlist for
Rekordbox** (after applying) writes the changed tracks as a playlist you can
import there and select all. This worked in a test for a track whose cover
Rekordbox didn't have; whether Reload Tag also replaces a cover Rekordbox
already shows isn't confirmed yet.

To skip the checking, turn on **Add artwork found online without asking**
in Settings. Then only Exact matches are added by themselves; Maybe ones
still wait for you. Those are backed up and can be undone too.

**Shrink covers.** Lists the covers that Health flags (too big, PNG or
unknown format, CMYK, progressive JPEG) and shows each one's size before and
after, with the reason. Only the ones worth changing are ticked: covers that
are too big and get smaller, covers in a format players can't show (CMYK,
unknown), and progressive JPEGs or PNGs that shrink by at least a fifth.
The rest stay listed but unticked, because turning a JPEG into a new JPEG
loses a little quality and often doesn't make the file smaller; tick them
yourself if you know a player of yours needs it. Next to the **Shrink**
button OpenCrate shows how much space the ticked covers free up and how many
of them will now show on every player (CMYK, PNG and progressive covers become
plain JPEGs). Backups, undo and Engine DJ work as above.

**Where it looks.** For each track OpenCrate tries, in this order, stopping
as soon as one gives an Exact match: (1) your own computer: a `cover.jpg`
(or `folder.jpg`, `front.jpg`...) in the track's folder, another track of the
same album that already has a cover, and the cover Rekordbox or Engine DJ
already keep for the track (Engine's is a small 256 px copy, marked "low
resolution"); then (2) iTunes, (3) Deezer, (4) Discogs, if you added your
own token, and (5) MusicBrainz with the Cover Art Archive. To keep lookups
quick, only this computer, iTunes and Deezer are on to start with; Discogs
and MusicBrainz are slower (one request a second each) and you switch them
on yourself. Four tracks are looked up at the same time. After a lookup the
screen shows what each source matched, so you can see which are worth
having on. Each cover in the list says where it came from. Settings → Tidy &
backups → Missing artwork lets you choose the sources, and add a **Discogs
token** (create a free
one at discogs.com → Settings → Developers → Generate new token; **Test
token** checks it). Discogs is the best source for vinyl and underground
releases. The token is only sent to Discogs.

Searching the online services sends only the artist and title text (and the
album, if the track has one); no files are uploaded. OpenCrate keeps to
MusicBrainz's limit of one request per second, so a long list takes a
while, and you need an internet connection.

### Health

**Check all files** reads every audio file (nothing is changed) and reports
problems, grouped by how serious they are:

- **Problems:** missing or empty files.
- **Warnings:** files changed since they were imported, accented names
  stored differently on disk than in the library (fine on a Mac, but
  Linux-based players such as Denon's won't find them on a USB stick),
  hidden macOS `._` files, risky characters in file names, formats most
  players can't play, old ID3v2.2 tags, unusual or oversized artwork,
  tracks listed twice, tags OpenCrate couldn't read.
- **Good to know:** very long paths, high sample rates (above 48 kHz /
  24-bit), missing artwork, progressive JPEG artwork, duplicate tracks.

Click a group to see its tracks. The check uses all your computer's cores, so
a big library is read quickly.

Health also finds FLAC, WAV and AIFF files that were made from an MP3 or
another lossy file.
Saving an MP3 as FLAC makes the file bigger but doesn't bring the sound back:
the top of the spectrum stays empty. OpenCrate decodes every lossless file and
looks for the frequency where the sound stops, and reports it with what that
usually means (for example "about 128 kbps MP3"):

- **Fake lossless** (a warning): the sound ends below 19.5 kHz, the typical
  range of MP3 and AAC files up to about 256 kbps.
- **Possibly fake lossless** (good to know): it ends between 19.5 and 20.7 kHz.
  A 320 kbps MP3 ends there, but so does a master that was low-passed on
  purpose.

It's a hint, not proof. Files below 44.1 kHz, very quiet or very short files
can't be judged and are left out, and ALAC files (`.m4a`) aren't checked yet.
The first check is slower than the others because it decodes every lossless
file. OpenCrate remembers each file's result while the file is unchanged, so
later checks only listen to new or changed files.

### Duplicate files

**Tidy → Files → Duplicates → Find duplicates** looks for audio files that are
exact copies of each other (the same bytes, for example `Song.aiff` and
`Song-1.aiff`) across Rekordbox, Engine DJ and OpenCrate's own library on
this computer. Finding only reads files. Click a song to see its copies,
which libraries list each one, how many playlists and cues they carry, and
which copy stays: a name without a copy suffix (`-1`, `(1)`, `copy`) first,
then the one with more playlists, cues and rating, then the one added first.
Click another copy to keep that one instead, or untick a song to leave it
alone. Only identical files are listed, never the same song in another format
or mix (use **Merge duplicate songs** for those). The first search reads every
file that shares its size with another; later searches reuse what was read
while a file is unchanged. The ✕ in the status bar stops it.

**Remove copies** (button at the top and bottom, usable once you've found
duplicates): the extra copy's playlist places, cues, rating, tags and
versions move to the copy that stays, and the extra entry leaves OpenCrate's
library. If Engine DJ's library is kept in step (the **Changes go to** switch
on this screen, the same one as the other Tidy tools; on by default) the same
happens there: playlist places move to the copy
that stays, and its rating, hot cues, loops and beat grid fill gaps (what the
kept copy already has is never overwritten). Engine DJ must be closed, and
its library is backed up first. If no library lists the extra file any more,
it goes to the **Trash** (Finder's / Explorer's *Put Back* brings it back); a
file Rekordbox still lists stays where it is.

If Rekordbox's library is kept in step too (the **Rekordbox** switch in the
same row; Rekordbox must be closed, and its library is backed up first), every
Rekordbox playlist that held the extra copy gets the copy that stays in its
place (once, if it held both), and the rating is carried over if the kept copy
has none. The extra **track itself stays in Rekordbox's collection** for now,
so its file stays on disk too: select those tracks in Rekordbox and use
*Remove from Collection*; the next time you run Find duplicates they are the
only copies left. A pair is only changed in Rekordbox when the copy that stays
is in Rekordbox as well.

**Undo last removal** puts OpenCrate's, Engine DJ's and Rekordbox's libraries
back to how they were. It refuses if either changed since (so nothing you did
afterwards is lost) and says why. OpenCrate doesn't move files out of the
Trash itself: it lists them so you can use Put Back. A record of each removal
and a copy of OpenCrate's library from before it are kept in OpenCrate's data
folder (`duplicate-sets`).

### Moved files

If you moved or renamed music files outside OpenCrate, the songs show as
missing and won't play. **Tidy → Files → Moved files** finds them again and points
OpenCrate, Rekordbox and Engine DJ at the new files. Cues, loops, beatgrids,
ratings and playlists stay with the song.

1. **Search in:** OpenCrate suggests the folders where most of your music
   lives. Remove any you don't want, and **Add folder…** for the place the
   files moved to (a different drive, a renamed folder).
2. Click **Find moved files**. OpenCrate looks at every audio file in those
   folders and compares it with each missing song by file size and length.
   Nothing is changed.
3. Every found song is labelled:
   - **sure**: the size is exactly the same and the length agrees. These are
     ticked for you.
   - **maybe**: the file name and length agree but the size differs (the file
     was re-tagged), or only the size agrees. Not ticked; check them.
   - **choose**: several files fit. Pick the right one from the list.
   Files that already belong to another song in your library are never offered.
4. Click **Point … songs at their files**. Rekordbox and Engine DJ must be
   closed. Each library is backed up first, as with every change OpenCrate
   makes. **Undo** (next to the result) puts every library back on the old
   locations; it also appears under Convert's history.

Your audio files are never moved, renamed or deleted. Songs that aren't found
stay as they were; add the right folder and search again. Only the libraries
on this computer are searched: songs on a USB stick or in a Rekordbox XML file
aren't checked.

### Tag lookup

Fills in **album, year, label and genre** from online services (iTunes, and
Discogs and MusicBrainz if you switched them on in Settings → Tidy & backups
→ Missing artwork; labels come only from Discogs). Choose which of the four
fields to fill, then click **Find tags**: OpenCrate lists the tracks missing
at least one of them (unless you untick that) and looks them up online in the
same step (**Just list them** only lists; **Look up online** then searches).
Results appear as they come
in, in one list: tracks where only a likely match was found (**Maybe**) are
at the top for you to check, sure matches (**Exact**) are ticked, and tracks
with no match are at the end. Every change is shown field by field (for
example "Genre: — → Dance"), and you can untick single fields.

Rules that keep your library safe: **titles and artists are never touched**
(they are what OpenCrate searches by) and **nothing is ever cleared**. By
default only empty fields are filled; **Replace differing values too**
also overwrites existing ones. For the year, OpenCrate uses the original
release year, not a compilation's or a reissue's. Applying works like the
other Tidy parts: the audio files, Engine DJ and Rekordbox are updated (each
backed up first), and Undo in Backups puts everything back. If a song is on
several albums you see the one OpenCrate picked before you apply, and can
untick it.

### USB stick

Checks a DJ USB stick with a Rekordbox export and/or an Engine DJ library.
Nothing on the stick is changed, except junk you choose to delete.

1. Pick the stick and click **Check stick**.
2. OpenCrate shows:
   - the stick's **file system** (FAT32 and exFAT are safest; OpenCrate warns
     about Mac-only or Windows-only formats),
   - what's on it (tracks in the Rekordbox export and Engine library),
   - which **Rekordbox databases** it has. Rekordbox writes two: one for
     newer players (CDJ-3000X, XDJ-AZ, OPUS-QUAD, OMNIS-DUO) and one for
     older players (CDJ-2000NXS2, XDJ-XZ, CDJ-3000 before firmware 3.30).
     If both are there but list different playlists or tracks, OpenCrate says
     which, because newer and older players would then show different
     things. Exporting again from Rekordbox 7.2.11 or newer fixes it,
   - **junk files**: macOS `._` files and `.DS_Store` files, and a leftover
     Rekordbox export lock,
   - **track problems**, with each track's position in the export
     (`#670 · …`). Players import tracks in this order, and some stop at a
     track they can't handle, so the position helps find it.
3. **Delete selected junk** removes only the junk files you tick. Your
   tracks, playlists and exports are never touched.

---

## Remote library: players browse OpenCrate over the network

**Settings → Remote library** lets Denon / Engine OS players (SC6000,
Prime) on the same Wi-Fi or network browse and play the songs in OpenCrate's
own library, the way Engine DJ's "Engine Remote Library" does, without a USB
stick. Turn it on, then on the player open the computer's library; OpenCrate
asks "Allow this player?" each time a player connects. Only
songs in OpenCrate's own library are shared, and only with players you allow.

- It works only while **Engine DJ is closed** (both would use the same
  network ports); OpenCrate starts sharing by itself when Engine DJ closes.
- The player shows playlists, the whole collection, search, artwork, and
  plays the music from your computer; the cues, loops and grid it shows are
  the ones OpenCrate uses for the song.
- The player lists OpenCrate by a short name such as "MacBook of Dennis"
  (your computer's type and name), so it fits in the player's source list.
- A change you make in OpenCrate while a player is connected (a new title,
  a song added to a playlist, a cue you move) shows on the player within a
  second or two, and a cue you set or remove on the player shows at once in
  a deck that has the song loaded. Hot cues you set in OpenCrate's deck are named "Cue 1", "Cue 2"... and saved loops "Loop 3" (by pad number) on the first pad no hot cue uses, since Rekordbox shares its 8 pads between hot cues and loops; saved loops reach the player and loops you save on the player come back.
- **Cues and loops you set on the player are saved in OpenCrate** as your
  own cues for that song (Versions keeps the cues it had before, so nothing
  is lost). Only hot cues and loops are exchanged; memory cues stay in
  OpenCrate. The player always sorts its list by title.
- **Beatgrid edits** on the player are saved in OpenCrate the same way as
  cues (the grid it had before stays in Versions), and a grid you edit in
  OpenCrate's deck reaches the player.
- **Star ratings** go one way: a rating you set in OpenCrate shows on the
  player, but the player doesn't report ratings you change on it (checked
  on an SC6000: nothing is sent), so change ratings in OpenCrate.
- Other programs on the network can see the shared library only after you
  allow their player; nothing is shared while the setting is off.

## Convert: changing audio formats

Converts tracks to FLAC, WAV, AIFF, Apple Lossless (ALAC), AAC or MP3. The
converter (FFmpeg) is part of OpenCrate; there is nothing to install.

**Choose your default format** in Settings → Convert (AIFF to begin with).

**Convert new songs automatically.** Tick **Convert new songs automatically
when they are added to OpenCrate** in Settings → Convert (off to begin with).
After that, songs you drag into OpenCrate (or into a playlist) or add with
**Add music** are converted to your default format first, the library points at
the converted file, and only then are they analysed. Songs that can't be
converted without losing quality, or that already have a converted copy beside
them, are added as they are. The status bar shows the progress and a
**Cancel** button.

**Convert some tracks.** Select them in the Library and choose **Convert to
AIFF** (or your default format) from the track menu. It starts at once; the
status bar shows the progress and a **Cancel** button. Afterwards a message
tells you how many were converted and how many were skipped and why.

**Convert a whole library or playlists.** Open the **Convert** tab, choose
where to look (the whole library, one library, or ticked playlists), and click
**Scan**. OpenCrate checks every file and shows what it found: how many
files can be converted (by current format, with their total size), how many
are already in the target format, which were skipped and why, and any missing
files. Click **Convert N files** to run them; **Cancel** stops after the
song being converted (files already done stay done).

For every conversion the original file is never changed or deleted. The new
file goes next to it, with the new extension (a number is added if the name is
taken). Tags and embedded artwork are copied (WAV and AIFF files can't carry
artwork).

**OpenCrate never makes a file "better" than it is.** Files that would only
get bigger are skipped, and the scan doesn't offer them:

- a lossy file (MP3, AAC) can't become FLAC, WAV, AIFF or ALAC,
- a lossy file can't be written at a higher bit rate than it has (a 192
  kbit/s MP3 to AAC stays at 192), and converting an MP3 to MP3 at the same
  rate is refused,
- lossless files (FLAC, WAV, AIFF, ALAC) can become anything. They keep
  their bit depth (24-bit stays 24-bit).

**Switch tracks to the new files.** By default (Settings → Convert, or the
box in the Convert tab) the track in OpenCrate, Rekordbox and Engine DJ is
pointed at the converted file instead of the original. Cues, loops,
beatgrids, ratings and playlists stay with the track; Engine DJ's cue and
beatgrid positions are adjusted for the difference in MP3 timing between the
apps. Rekordbox and Engine DJ must be closed (OpenCrate tells you before it
converts anything if one is open), and each library is backed up first.
**Undo switch**, and the **Earlier switches** list in the Convert tab, put the
libraries back on the original files. The original files stay on your disk
either way; delete them yourself when you are happy.

Cue positions on a converted MP3 haven't been checked against real players
yet. After converting to MP3 or AAC, play a few cues to make sure they still
land where they should, and undo the switch if they don't.

---

## Player Preferences: settings on a USB stick

The **Player Preferences** tab (in **Sync**, next to **Libraries** and **USB stick**) edits what a DJ player takes from a USB stick, the
same settings Rekordbox calls **My Settings** (Preferences → DJ System).
At the top, each plugged-in stick is a button, next to **This computer**
(Rekordbox's own copy, and Engine DJ's profiles); click one to see its
settings, then choose **Rekordbox** or **Engine DJ** below. The settings are on
three pages, as Rekordbox groups them: **Player** (quantize, auto cue,
sync, time mode, tempo range, jog, display and brightness, language and
more), **Mixer** (fader curves, headphones, talk-over, MIDI) and
**General** (overview waveform, key display).

- Click a choice to change a setting; changed ones are marked. **Save**
  writes them. The old settings files are copied to OpenCrate's backups
  first (in `player-settings`), and only the settings you changed are
  touched.
- **Keep Rekordbox's own settings the same** (on by default): when you
  save a stick's settings, Rekordbox's own My Settings on this computer get
  the same values, so Rekordbox doesn't ask "Do you want to update My
  Settings on the device?" when you plug the stick in. This needs Rekordbox
  closed; if it's open, the stick is saved and OpenCrate says Rekordbox's
  own weren't changed. A change you make in Rekordbox itself shows up here:
  a stick whose settings differ from Rekordbox's offers **Use Rekordbox's
  settings**.
- **Reset** gives the stick (or Rekordbox) Rekordbox's own default
  settings. **Copy from** another plugged-in stick takes over its
  settings. If a stick has no settings files yet, **Create** makes them.
- A settings file OpenCrate doesn't recognise (damaged, or from a newer
  Rekordbox) is never overwritten: OpenCrate says so instead.

For a USB stick there are four more pages, Rekordbox's **Category**,
**Sort**, **Column** and **Color** preferences:

- **Category** and **Sort:** an *active* list (in the order a player shows
  it) and an *inactive* list. Select an entry, then use the arrows to make
  it active or inactive and **Up** / **Down** to move it. Rekordbox keeps
  some entries (Track, Playlist, History, Search, Folder; Default and
  Alphabet in Sort) always on.
- **Column:** the item a player shows next to the track name (newer players
  only).
- **Color:** the names of the eight track colours.

**Save** here changes both of the stick's Rekordbox databases (the older
one that CDJ-2000 style players read and the newer one) in step, after a
backup. Rekordbox must be closed. Don't change these in Rekordbox itself
on a stick OpenCrate exported: Rekordbox 6.8.7 damaged such a stick when a
category was added.

### Engine DJ profile

Choose a stick, then **Engine DJ**, to edit the profile on an Engine DJ
stick (Denon, Numark and other Engine players): sync mode, quantize, speed
range, track end warning, waveform style, player colours and the rest of
what Engine DJ's own preferences hold. A stick keeps **one** profile, with
no name; Engine DJ's named profiles live on this computer.

- Choosing a stick opens **the profile that is on the stick** (first in
  the **Profile** menu, under the stick's name; it says "same as …" when
  its settings equal one of Engine DJ's profiles). The menu's other
  entries are Engine DJ's profiles from this computer: **picking one puts
  it on the stick straight away** (the stick's old profile is backed up
  first).
- Click a choice to change a setting, then **Save**: that changes the
  stick's own profile only. The old file is backed up first (in
  `player-settings`). Engine DJ must be closed.
- **Save as profile** stores the stick's settings as a new named profile
  for Engine DJ on this computer. An existing profile is never overwritten.
- The stick's own profile is listed first, under the stick's name, as in
  Engine DJ.
- Under **This computer** you can edit Engine DJ's own profiles, and each
  plugged-in stick's profile, the same way (with a backup). Handy for trying a change: edit one, pick it in
  Engine DJ and see what it does, before touching a stick.
- **Nudge Sensitivity** and **Track End Warning** are sliders. The page
  has OpenCrate's own look; **Settings → Appearance → Engine DJ profile
  settings** can switch it to a copy of Engine DJ's preferences window
  (flat cells, the chosen one green and underlined).
- **Deck colors:** pick the **Device** (Players, 2 Deck Consoles or 4 Deck
  Consoles), then click a coloured cell in the grid (a player's Layer A or
  B, or a console deck) to open Engine DJ's colour wheel and click one of
  its eight colours. Changed cells get an outline until you save.
- The settings are grouped and named as in Engine DJ's own profile window
  (Playback, Cues/Loops, Display, Safety, Library, Deck colors).  A profile file OpenCrate doesn't
  recognise is never overwritten.

---

## Backups: undoing changes

### Libraries

Every backup OpenCrate made of your DJ libraries: which app, when, why, and
how many tracks changed since. Select one to see exactly which tracks were
added, removed or changed since then. **Restore** puts the library back
exactly as it was; the current state is backed up first, so a restore can
be undone too. The DJ app must be closed. OpenCrate keeps the 20 most recent
backups per library. Each backup shows its size (an Engine DJ library backup
is typically 50 MB), and the tab shows how much space all backups use. To free
space, tick backups and choose **Delete selected…**, or use **Keep newest…**
to delete everything older than the newest few of a library. OpenCrate asks
first and tells you how much space it frees. A deleted backup can't be
restored or brought back.

### Tag changes

Every time Tidy changed audio files: what changed in which file, and
whether Rekordbox and Engine DJ were updated. **Undo these changes**
restores the files exactly as they were (byte for byte) and puts the old
values back in Rekordbox and Engine DJ. Artwork changes (Tidy → Files → Artwork) are
listed here too; undo those in Tidy → Files → Artwork. Each record shows how much disk
space its backups use. **Delete selected…** (or **Delete undone records…**)
removes records and their backups to free space, after asking; those changes
can then no longer be undone.

---

## Cloud backup

**Settings → Cloud** keeps copies of your libraries and your music somewhere
other than your computer's drive, so a lost or broken computer doesn't take
them with it. Once you've chosen where, OpenCrate can back up by itself, or you
press **Back up now**. USB sticks aren't included. You can also set this up in
the first-start setup.

**Where.** Choose **A folder**: one that Dropbox, Google Drive, OneDrive or
iCloud Drive keeps in step (that service then uploads it), or a folder on a
network drive (NAS). OpenCrate makes an `OpenCrate` folder inside it. Or
choose [**A cloud service or server (no app needed)**](#without-the-services-app),
where OpenCrate sends the files itself.

### Without the service's app

This needs an extra module, which OpenCrate offers to download (about 30 MB,
Apple Silicon Macs for now). Pick a
**Service**:

- **Dropbox, OneDrive, Google Drive, pCloud, Box:** press **Connect …** and
  sign in in your browser. You have five minutes; **✕** in the status bar
  stops it. OneDrive uses your own default drive. With Google Drive,
  OpenCrate only gets to see the files it put there itself, not the rest of
  your Drive. Google Drive can show **isn't set up in this copy of
  OpenCrate**: then use a folder that Google Drive's app keeps in step.
- **WebDAV server** (many NAS boxes, Nextcloud): the address, user name and
  password. The address must start with `https://`. For a server without
  encryption you can tick **Allow http**, but then anyone on the same network
  can read your password and files.
- **SFTP server:** the server's name, port (usually 22), your user name, and
  a password or a private key file (with its passphrase, if it has one).
  **Folder on the server** is optional; without it your home folder there is
  used. The first time, OpenCrate saves the server's key and shows its
  fingerprint. If the server ever presents another key, OpenCrate refuses to
  talk to it. If you know why it changed (the server was reinstalled),
  **Disconnect** and connect again.
- **S3 storage** (Amazon S3, Backblaze B2, Wasabi, MinIO and others): the
  endpoint (empty for Amazon), the region, an existing bucket, and the access
  key and secret key.

**Connect** tries the account first (for a server, by writing a small file and
removing it again), and only an account that works is saved. Sign-ins and
passwords are kept in a file called `rclone.conf` in OpenCrate's data folder,
readable only by your user account on the computer. Server passwords there are
scrambled, not truly encrypted, so treat that file as secret. It is never part
of a cloud backup. **Disconnect** forgets the sign-in; the backups stay where
they are. Deleted backups may stay in the service's own bin for a while and
count towards your storage there.

**Moving to another place** (say from Dropbox to OneDrive). Choose the new
place as above. OpenCrate then offers **Move them here**, which copies your
earlier backups across and checks that every file arrived. The old place is only
read. The files pass through your computer, so a large music backup can take
hours; if it's interrupted, press the button again and it carries on. Once
everything is there you can **Delete old copies…**, or leave them. Nothing is
deleted unless you ask. If several computers back up to the same place, their
backups all move, but each computer has to be pointed at the new place itself.

**What to back up.** Tick what you want; each shows its approximate size.
Everything is ticked to begin with.

- **OpenCrate library:** your playlists, cues, grids, tags and settings in
  OpenCrate. Sign-in tokens (such as your Discogs token) are left out.
- **Rekordbox library:** its database, `master.db`. It may include your
  Rekordbox account details, so keep the backup folder private.
- **Engine DJ library:** the databases of your Engine Library on this
  computer.
- **Traktor collection:** `collection.nml`: songs, playlists, cues, loops and
  beatgrids.
- **Rekordbox analysis files:** waveforms, beatgrids and artwork (Rekordbox's
  `share` folder). Rekordbox keeps its beatgrids only here, so without these
  a restore can't bring your grids back. The first upload is large (often
  hundreds of MB); later ones send only what changed.
- **Music files:** the audio files your libraries on this computer list,
  each once, with their number and total size. Songs that are only on a USB
  stick aren't taken. Files that are only online (iCloud, OneDrive or Dropbox
  "online only") are skipped, because reading them would download them. The
  first upload can take hours; later ones send only new and changed files.

**Room.** Under the list OpenCrate shows how much space is free there, when it
can tell. For a folder that a cloud service syncs, that is the room on your
drive: your cloud plan needs room too, which OpenCrate can't see. If your music
is bigger than the free space, you get a warning. The libraries are always
backed up first, so music that doesn't fit never costs you the library backup;
OpenCrate says what was left out. You can stop a backup with **✕** in the
status bar; what is already uploaded stays, and the next backup carries on.

**Back up automatically** (on by default) works as soon as you have chosen a
place. It backs up your ticked libraries when OpenCrate starts and a few
minutes after something changed. **Music files** join only after you have
pressed **Back up now** once with them ticked, so choosing a folder never starts
a many-gigabyte upload by itself. A backup shows in the status bar, with **✕**
to stop it, and you can quit while an automatic one runs: it carries on another
time. If there is no internet or you stopped it, it waits until the next start
or until you press **Back up now**; an unplugged drive is waited for. A DJ
library whose app is open is backed up after you close the app.

**Interrupted uploads carry on.** If a backup is cut off (you quit, stop it,
lose the connection or the computer sleeps), nothing already uploaded is sent
again; only the file that was halfway starts over. With automatic backups on,
it continues at the next start, music included; otherwise press **Back up now**.
To stop an unfinished music upload for good, untick **Music files**.

**The cloud next to a library.** In the sidebar, each library that is backed up
shows a small cloud. Hover over it to see when it was backed up.

| Icon | Meaning |
|---|---|
| Cloud with a checkmark | Backed up, and nothing changed since (including your music, if ticked) |
| Cloud with dots | Something changed or is missing; the tooltip says what happens next |
| Cloud with an arrow | Backing up now |
| Orange cloud with **!** | Copied into iCloud Drive, but iCloud hasn't uploaded it yet |

What the checkmark means depends on where the backups go. With iCloud Drive on
a Mac, OpenCrate asks macOS and shows the checkmark only once the files are
really uploaded; if the orange cloud stays, check that your iCloud storage
isn't full. With Dropbox, Google Drive, OneDrive or a network drive as a
folder, it means the files are copied into that folder: the service's own app
uploads them, so check it is running and has room. With a cloud service or
server without its app it means they are uploaded. Libraries with no cloud aren't in the
backup (not ticked, never backed up, a Rekordbox XML file or a USB stick).

**Close Rekordbox, Engine DJ and Traktor first.** One that is open is left out, and
OpenCrate says so. Backing up a DJ library also makes the usual copy under
**Backups → Libraries**.

Each computer keeps its 5 newest cloud backups, the newest one of each of the
last 14 days that had one, and the 5 newest you made yourself. The list shows
the backups
of every computer that uses the same folder, with **Restore…** for each part
and **Delete** for the whole backup.

**Restoring**

- **OpenCrate library:** it is downloaded and checked, and replaces your
  library when you next start OpenCrate (**Restart OpenCrate now**, or
  **Don't restore** to change your mind). The library it replaces is kept in
  OpenCrate's data folder (a file starting `krate.db.before-restore-`).
  Anything you changed after the backup isn't in the restored one, including
  changes that were still waiting to be written to Rekordbox or Engine DJ.
  A backup from a newer OpenCrate is refused: update first.
- **Rekordbox, Engine DJ or Traktor library:** close the DJ app. After you
  confirm, the library is downloaded, checked and put back. What it held until
  then is backed up first, so **Backups → Libraries** can take you back. This
  works only if the library is in the same place as when it was backed up;
  otherwise OpenCrate says so. The downloaded copy stays under **Backups →
  Libraries**, marked with a small cloud.
- **Music files:** songs that are missing on this computer are copied back to
  where they were. Files that are already there are never replaced or
  deleted. If a drive isn't connected, the rest is restored and OpenCrate says
  how many are left.
- **Rekordbox analysis files:** close Rekordbox. Files that differ are copied
  into the `cloud-restores` folder in OpenCrate's data folder and then
  replaced, missing ones are added, and none are deleted. To get a whole
  Rekordbox library back, restore both the library and its analysis files.

Songs are remembered by where their files are, so on another computer the
libraries only find music that is in the same place.

---

## Settings

Settings are grouped in a sidebar:

- **General → Updates:**
  - **Install updates automatically:** downloads new versions in the
    background and installs them when you quit OpenCrate.
  - **Tell me about updates** (default): shows a banner; you decide when.
  - **Don't check for updates.**
  - **Check now** looks right away. If you skipped a version, **Offer it
    again** brings it back.
- **General → OpenCrate's data:** the folder where OpenCrate keeps its own
  data: its library (OpenCrate's own playlists, the list of your DJ
  libraries), the backups it makes before changing your DJ libraries, and
  downloaded modules. Your music and your DJ apps' libraries aren't part
  of it. **Change folder…** copies everything into an empty folder you
  choose (for example on a bigger or external drive), checks the copy,
  and uses it after you restart OpenCrate; the old folder is left as it
  is, so you can delete it yourself once you're happy. **Use the standard
  folder** goes back (after a restart) to the standard folder, which holds
  your data as it was when you moved it away; anything done since then
  stays in your folder. Don't use a folder that Dropbox, Google Drive,
  OneDrive or iCloud Drive syncs: a library that is in use can be damaged
  there (OpenCrate warns you). Use [Cloud backup](#cloud-backup) instead. If
  your folder can't be found when OpenCrate
  starts (an unplugged drive), OpenCrate says so and doesn't open
  anything else in its place: connect the drive and restart.
- **General → DJ libraries:** the libraries you chose not to be asked
  about at startup. **Ask again** offers one again the next time OpenCrate
  starts.
- **Analysis:** **Analyse tracks automatically** (on by default) decides
  whether tracks you add to OpenCrate are analysed by themselves. Turn
  it off to analyse only what you pick with right-click → **Analyze**.
  **Wait for the power adapter** pauses automatic analysis while the
  computer runs on battery and carries on once it's plugged in. Analyze
  always works, and the ✕ in the status bar stops a running analysis.
  **Songs analysed at once** runs several analyses side by side. The
  starting value and the limit depend on your computer: OpenCrate looks at how
  many fast cores and how much memory it has (on a Mac with 4 fast cores and
  16 GB, it starts at 2 and allows up to 6; a bigger chip gets more, a small
  laptop fewer). Each one uses about 0.8 GB of memory. In a test on that Mac, 2
  at once was about 1.5× faster and 4 about 2×; beyond the number of fast cores
  it stopped helping (8 was slower than 1). If there isn't enough free memory
  when analysis starts, OpenCrate uses fewer. Lower it if you play out of
  Rekordbox or Engine DJ while OpenCrate analyses.
  **BPM range** (Auto, 58 - 115, 68 - 135, 78 - 155, 88 - 175 or 98 - 195)
  makes the analyser halve or double a tempo that falls outside it, so a
  tempo isn't found at half or double speed; it applies to tracks analysed
  from then on (right-click → **Analyze** redoes one). **Key notation**
  shows keys as stored, with Sharps (C#m), Flats (Dbm), Open Key (12m) or
  Camelot (12A) in the track list and on the decks; the stored key never
  changes. **Find missing keys** works out the key of songs in OpenCrate's
  own library that have none (it only fills empty keys; the ✕ in the status
  bar stops it).
- **Appearance → Theme:** Match OS theme (light or dark as your computer is
  set, changing with it), Dark, Light, Gray, High contrast or Classic
  Winamp.
- **Appearance → Accent colour:** pick any colour (click the square for a
  colour wheel, or one of the dots) for the highlight of the chosen tab,
  buttons and selections, on top of the theme. "Use the theme's colour"
  goes back. The menus inside Sync, Tidy and Backups are highlighted the
  same faint way as the main tabs.
- **Appearance → App icon:** the picture shows the icon OpenCrate has now;
  click it to open a window with all the choices (a vinyl record and DJ
  headphones on white glow (the standard), dark, white, pastel, bright and gradient backgrounds) and
  click one to use it. It changes the icon in the Dock (Mac) or on the
  taskbar (Windows) while OpenCrate is open, and is applied again each
  time you start it. The icon of the app file in Finder or Explorer, and
  the one shown when OpenCrate is closed, stay the standard one.
- **Appearance → Track list size:** a slider from smaller (more tracks on
  screen) to larger, with a preview; the list follows as you drag.
  **Reset** goes back to the standard size.
- **Appearance → Track list waveforms:** the small overview waveform of
  each track. **Where:** faint behind the title (the default) or in its
  own **Waveform** column (move, resize or hide it like the other
  columns). **Colours:** **Blue**, **Tri-band** (bass, mids and highs
  layered in blue, orange and white) or **RGB** (red = bass, green =
  mids, blue = highs), the same looks as the deck waveforms. Tri-band
  and RGB need the track's frequency analysis, which Rekordbox, Engine
  DJ and OpenCrate's own analysis provide; a track without it is drawn
  blue. **Shape:** **Full** (mirrored around the middle) or **Half**
  (one side, rising from the bottom). The sample rows show your choice
  at once. After updating, OpenCrate reads your Rekordbox and Engine DJ
  libraries once more to pick up the frequency data.
- **Appearance → Album art:** show or hide covers in the track list and on
  the decks. OpenCrate keeps small copies of the covers (in your computer's
  cache folder), so they appear right away instead of being read from the
  audio files each time; a changed cover is picked up automatically. The
  section shows how many are cached and how much space they use. **Clear
  all** empties the cache; **Choose playlists…** clears only the covers of
  the playlists you tick (ticking a folder includes everything inside).
  Each playlist and folder shows how much space its covers take, and the
  button shows what clearing the ticked ones frees (tracks in several
  playlists count once).
  Cleared covers are read from the files again as they come into view.
- **Player & mixer:**
  - **Waveform frame rate:** the waveforms move as smoothly as your screen
    allows (up to 120 Hz on ProMotion MacBooks). **Always** caps it at 120
    or 60 fps; **On battery** sets a separate cap while unplugged (60 fps
    unless you change it). Lower caps use less power. **Show the frame
    rate** shows the screen's rate and the waveform frames drawn per second
    (whichever deck is playing) next to the 1 deck / 2 decks / 4 decks
    buttons.
  - **Deck waveforms:** **Blue** (one colour), **Tri-band** (bass, mids
    and highs layered in blue, orange and white) or **RGB** (red = bass,
    green = mids, blue = highs).
  - **Decks:** 1, 2 or 4 decks, and **Performance mode** (the same as the
    buttons in the player).
  - **When OpenCrate starts:** **Start maximized**, **Start minimized** or
    **Remember the last state** (open or minimized, as you left it). Also
    **Minimize on other screens** (on unless you turn it off): collapses the
    player while Sync, Tidy, Backups or Settings is open and opens it again
    in the library.
  - **EQ controls:** **Knobs** or **Kill buttons**.
  - **Mixer EQ:** the mixer whose EQ the decks copy, so a mix you prepare
    sounds close to how it will in the booth: Pioneer DJM-900NXS2, DJM-A9,
    DJM-V10 (4 bands), AlphaTheta Euphonia (its 3-band isolator),
    Allen & Heath Xone:92 and Xone:96 (4 bands). Each one lists where its
    figures come from. Pioneer doesn't publish the exact curves of the
    DJM-900NXS2 and DJM-A9, so those two are approximations. Switching puts
    the EQ knobs back in the centre.
  - **Playback:** **A loaded track starts at** its cue point (as before) or
    the start of the track (0:00). **Sync matches** Bar (downbeats line up,
    falling back to the beat for half or double time), Beat (as before) or
    Tempo only (no phase jump). **Sync button:** a click switches sync on and
    off, or a click switches it on and Shift+click off. **Quantize new cues and
    loops to** Off, 1/4 beat, 1/2 beat, 1 beat (as before) or 1 bar; the deck's
    Q button still switches it on and off. **Time display:** *Static* shows
    the track's original time; *Dynamic* scales elapsed and remaining time by
    the tempo fader, so it shows the real time left. **Waveform zoom:** 2 to
    60 seconds of track on the deck waveform (the magnifier buttons still
    change one deck).
- **Audio → Sound format:** **Sample rate** (the device's own, or 44.1, 48,
  88.2 or 96 kHz) and **Buffer size** (the device's own, or 128 to 2048
  frames: smaller means less delay but can crackle). Only what your device
  supports is offered. If it can't do a choice OpenCrate plays with the
  device's own setting and says so. Changing one reloads the decks: tracks
  pause and stay where they were.
- **Audio → Mixing:** **Mix in OpenCrate** (default): **Main output** (1/2,
  3/4 and so on, for an audio interface or DJ controller), **Headphones**
  (**Off**, or another pair) and the **Crossfader** and **Volume faders**
  curves. **External mixer:**
  the outputs of **Deck A**, **B**, **C** and **D**. Each deck needs outputs
  of its own: a loaded deck whose outputs the device doesn't have, or shares
  with another, stays silent and OpenCrate says which. The limiter isn't
  used. Headphones and an external mixer need a device with at least
  two stereo outputs. If the chosen ones aren't available, OpenCrate plays
  the mix and says so. Changing outputs reloads the decks; choosing another
  output device sets them back to the first pairs, with headphones off. Any
  channels not chosen stay silent.
- **Library → Cues:** **Hot and memory cues** (default), **Hot cues only** or
  **Memory cues only**: which cues the deck cue list shows and Sync to Engine
  DJ copies (Engine DJ has no memory cues, so they go into free hot cue
  slots). It never deletes or overwrites anything in a library. The Rekordbox
  writers don't use it yet.
- **Audio → Output device:** where the decks play: **System default**
  (your computer's sound setting) or a specific device such as headphones,
  an audio interface or a DJ controller. Switching pauses anything playing;
  loaded tracks stay where they were, with their tempo, EQ and sync. If the
  chosen device is unplugged, OpenCrate uses the system default until it's
  back. **Refresh list** looks for newly connected devices.
- **Sync → Main library:** **Use OpenCrate as my main library** copies your
  whole Rekordbox and Engine DJ libraries on this computer (the ones
  OpenCrate finds) into OpenCrate's own library: every song (where its file is;
  nothing is copied or moved), every playlist, and each library's cues, loops,
  grids and track info, kept as versions your Settings defaults choose from
  (Rekordbox's sampler files are left out). It also remembers which song in
  OpenCrate is which track in each library, and each library's own id.
  OpenCrate asks first and only reads your libraries; nothing in them changes.
  You can do it again later: songs already there aren't added twice. Keeping
  the libraries in step with each other from OpenCrate has started: see
  **Passing changes on** below.
- **Sync → Passing changes on** (on by default once you've used OpenCrate as
  your main library): playlist changes you make in OpenCrate's own library
  (a new playlist or folder, renaming, moving, songs added or removed,
  reordering) are written into Rekordbox and Engine DJ by themselves, with a
  backup of each first. If one of them is open, the change waits and is
  written when it closes (or when OpenCrate next starts); the message after
  the edit says which. A playlist OpenCrate has and the other app doesn't is
  created there. Star ratings, track info (title, artist, genre …), cues,
  loops and beatgrids you change in OpenCrate go the same way, and wait the
  same way when the app is open. **Deleting a playlist or folder is not passed
  on** unless you also tick **Mirror deletions too**: then it is deleted in
  Rekordbox and Engine DJ as well (never the songs, only playlists and
  folders). Songs that aren't in Rekordbox or Engine DJ yet are not added by
  this; use Sync → From OpenCrate for that. **What you change in Rekordbox
  or Engine DJ comes back** into OpenCrate when you close that app (and when
  OpenCrate starts): playlists (new ones, added songs, the order of songs, and
  with Mirror deletions on, deleted ones and removed songs), star ratings,
  track info, cues, loops and beatgrids, and songs you added there. The other
  app then gets them from OpenCrate. Only changes made since OpenCrate first
  looked are followed. If OpenCrate has a change of its own waiting for a
  song, that change goes first and wins. Track info coming back changes
  OpenCrate's copy and the other app, not the tags inside your audio files.
  **Settings → Sync → Keep everything in step** switches passing on, taking back
  and mirroring on or off together; each can also be set alone, so you can keep
  your libraries apart and sync by hand instead.
- **Sync → Primary library:** edits you make in OpenCrate (ratings,
  playlists, cues and grids) in the primary library also go straight into
  your other libraries (one whose app is open gets them when it closes or
  with the next sync). If you have both Rekordbox and Engine DJ, Rekordbox
  is the primary library until you choose another. Once you've used
  OpenCrate as your main library, OpenCrate is the primary library. **None**: edits go
  only into the library you're viewing, and the others catch up when you
  sync.
  - **Sync automatically when Rekordbox closes** (off by default; with
    Rekordbox as the primary library): when you quit Rekordbox and its
    library changed, OpenCrate syncs it into Engine DJ in the background, like
    the Sync button with Merge, one way (changes made in Engine DJ wait for
    a manual sync). It's backed up and listed under Recent syncs, so it
    can be undone. If Engine DJ is open, a track changed in both apps, more
    than 200 tracks would change, or the two were never synced by hand,
    OpenCrate tells you to open Sync instead.
- **Sync → When something changed in both libraries:** for track info,
  rating, cues, loops and beatgrid: **Newest change wins** (default: the
  app that edited the track last; asks when that's unknown), **Ask me**,
  **The library I sync from wins**, **The library I sync into wins**, or
  for cues and loops **Keep both** (the other's go into free slots).
- **Tidy & backups:**
  - **Where Tidy writes its changes:** write into Rekordbox's library, and
    keep Engine DJ's library in step (both on by default). The same switches
    are on the Tidy screen.
  - **Missing artwork:** **Add artwork found online without asking** (off by
    default). Only Exact matches are added by themselves, and they are
    backed up and can be undone.
  - **Before changing audio files, back up…** **Tags and artwork only**
    (recommended: small backups, and undo still restores the exact original
    file) or **The entire file** (a full copy of every file before it's
    changed).
- **Cloud:** backups of your libraries in a synced folder; see
  [Cloud backup](#cloud-backup).
- **Modules:** optional parts OpenCrate downloads only when you want them, so
  the app itself stays small (audio analysis, file conversion and the
  like, as they become available). Each shows its size with **Download**,
  **Update** or **Remove**. Every module is signed by OpenCrate and checked
  before it's installed. A feature that needs a module offers the
  download the first time you use it. There are no modules yet.
- **Controllers:** DJ hardware over MIDI and USB; see
  [Controllers](#controllers-playing-from-dj-hardware).
- **About:** OpenCrate's version and licence. **Copy log** copies OpenCrate's log
  (what it did and any errors) for a bug report; **Show log file** opens
  its folder.

---

## Battery

On a laptop, the top right corner of the window shows the battery: its
charge, with a green bolt beside it while charging, or a plug while on the
power adapter but not charging. Next to it is the time: how long the
battery lasts on battery, how long until full while charging, or **Fully
charged**. **Charging on hold** means macOS is keeping the battery below
full to protect it. It updates within a couple of seconds of plugging in or
out. Computers without a battery don't show it.

---

## The status bar

The bar at the bottom shows what OpenCrate is doing (importing, scanning,
writing tags, syncing…) and, for each DJ app:

| Badge | Meaning |
|---|---|
| **Rekordbox open · read-only** | OpenCrate won't change Rekordbox's library until you quit Rekordbox |
| **Rekordbox closed · writable** | OpenCrate can write into Rekordbox (after a backup); keep it closed until OpenCrate is done |
| **Rekordbox · files only** | Writing into Rekordbox is off in Settings; use Reload Tag in Rekordbox |
| **Engine DJ open / closed** | The same for Engine DJ |

Hover over a badge for details.

---

## Not in OpenCrate yet

Planned, but not available in this version:

- More mixing tools: beat jump
- Filter and effects; keyboard shortcuts
- Controller effects, samplers, slip, reverse and loop roll
- Exporting to a USB stick from Engine DJ's library or an XML export
- Cleaning old copies of music off a stick
- Identifying songs by their sound (AcoustID); writing Rekordbox's own
  artwork
- Removing the extra duplicate tracks from Rekordbox's collection (Tidy → Files →
  Duplicates moves their playlist places and rating, but the tracks stay
  until you remove them in Rekordbox); tags in Rekordbox's My Tags
- Backups on a fixed schedule (cloud backups can be automatic when something
  changed; there is no timetable)
- Syncing OpenCrate's library between two computers

The Windows version hasn't been tested much yet; reports are especially
welcome.

---

## Reporting problems

Tell us what you did, what you expected and what happened, and include a
screenshot if you can. Settings → About → **Copy log** copies OpenCrate's log;
paste it into your report. It lists what OpenCrate did (imports, syncs, saves,
backups) and any errors, with file paths but no passwords. If a library looks wrong after a change, close the
DJ app and restore the backup from **Backups → Libraries** (or undo the
change in **Backups → Tag changes**) before doing anything else.

If OpenCrate shows **Please update OpenCrate** when it starts, your OpenCrate library
was last opened by a newer version. Click **Get the latest version** and
install it; nothing has been lost or changed. (Versions before 0.1.3 quit
straight away in this case instead of showing the message.)

---

OpenCrate is free software under the
[GNU General Public License v3.0](https://www.gnu.org/licenses/gpl-3.0.html).

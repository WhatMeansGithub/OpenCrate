# What's new in OpenCrate

## 0.1.34

### Fixed
- **Songs you add now reach Rekordbox and Engine DJ:** with passing changes
  on, files added to OpenCrate are also added to both libraries, together
  with the playlist they went into. If one of the apps is open, it gets them
  when you close it. Rekordbox still needs to analyse them.
- **Playlist changes no longer go missing on the way to Rekordbox and Engine
  DJ:** files dropped straight onto a playlist reached OpenCrate only. And when
  a change can't be passed on for any other reason, OpenCrate now says so and
  keeps it to try again, instead of dropping it without a word. It also tells
  you when a playlist went across without songs the other app doesn't have.
- **The deck's whole-track waveform shows the song's shape again:** loud songs
  looked like one solid block, even over a quiet intro.

## 0.1.33

### Fixed
- **Converted songs and playlists:** a song whose file was converted (or
  moved) could no longer be added to a playlist in OpenCrate's own library:
  it showed up for a moment and disappeared again. Removing or reordering it
  inside a playlist didn't work either. Songs already affected are repaired
  when OpenCrate starts.

## 0.1.32

### New
- **Four decks:** choose **4 decks** in the player: A and C on the left, B and
  D on the right, each deck complete with its own waveform, with a
  four-channel mixer between them. The pads of each deck switch between hot
  cues, loops, memory cues, key and beatgrid. Each deck has its own colour.
  Sync, external mixer outputs, controllers and timecode work with all four.
  [Player settings](app:settings/player)
- **A mixer between the decks:** with two or four decks, gain, EQ, headphone
  button, meter and volume fader sit together in the middle, with CUE and play
  next to it.
- **Phrase tracker:** above two or four decks, see every deck's beats and
  phrases on one time line, and how many bars or beats each deck is early or
  late against the master. Phrases of 4, 8, 16 or 32 bars.
  [Player settings](app:settings/player)
- **Performance mode:** the **Performance** button puts the player at the top
  of the window with your library below and hides the tabs, with a
  **Settings** button next to it.
- **Crossfader:** with two or four decks there's now a crossfader (A and C on
  the left, B and D on the right), with four curves: smooth, constant power,
  linear and sharp cut. [Audio settings](app:settings/audio)
- **Volume fader curves:** linear, gradual or fast.
  [Audio settings](app:settings/audio)
- **Headphone cue:** pick a second output for your headphones, then cue
  any deck and set the cue/mix balance and headphone volume. [Audio settings](app:settings/audio)
- **DJ controllers:** play the decks from MIDI and some USB HID hardware,
  using Mixxx's mappings (and one for the Denon DN-X1700), or assign controls
  yourself by pressing them. Lights and meters follow the decks, and a
  controller never replaces a playing track. Off until you switch it on. Tried
  with a Denon DN-X1700 mixer; other devices not yet. [Controller settings](app:settings/controllers)
- **External mixer:** send each deck to its own outputs and mix on a hardware
  mixer. [Audio settings](app:settings/audio)
- **Timecode control (DVS):** play the decks with timecode vinyl or CDs on a
  turntable or media player, in absolute, relative or internal mode, with a
  signal scope to set it up. Off until you switch it on. New: tried with a
  Denon SC6000 playing a timecode file, but not yet with real vinyl. [DVS settings](app:settings/dvs)
- **Save a timecode WAV** to try DVS from a USB stick on a media player,
  without a control record. [DVS settings](app:settings/dvs)

### Fixed
- Scratching backwards from the very end of a track no longer stops the sound.

## 0.1.31

### New
- **Import from Traktor:** the **Import** dropdown → **Traktor collection** reads Traktor's
  `collection.nml`: tracks, ratings, keys, beatgrids, cues, loops and playlists.
  OpenCrate reads it again when it has changed. [Go to your library](app:library)
- **Traktor is found by itself**, like Rekordbox and Engine DJ, and file
  windows for a Traktor collection open in your Traktor folder.
- **Sync from Traktor:** a Traktor collection can be the **From** of a sync
  into Engine DJ, with its cues, loops and beatgrids. [Open Sync](app:sync)
- **Sync into Traktor:** **Sync** → To: **Traktor** adds songs, playlists and
  folders to Traktor's `collection.nml`, and fills in missing track info,
  ratings, cues, loops and beatgrids (replacing is opt-in). **Rewrite** can also
  remove songs your source doesn't have from Traktor's collection (off unless
  you tick it). A backup is made
  first and Traktor must be closed. New: try it on a copy of your collection first. [Open Sync](app:sync)
- **Cloud backup:** Settings → **Cloud** backs up your OpenCrate library, your
  Rekordbox, Engine DJ and Traktor libraries, Rekordbox's analysis files (waveforms
  and beatgrids) and your **music files** into a folder that Dropbox, Google
  Drive, OneDrive or iCloud Drive syncs, or onto a network drive. Press **Back
  up now**; later backups send only what changed. Restore any part from the
  same screen; restoring music only adds what is missing. [Open Cloud settings](app:settings/cloud)
- **Backup without the service's app:** Settings → **Cloud** can also send the
  files itself to Dropbox, OneDrive, Google Drive, pCloud or Box (sign in in
  your browser), or to your own WebDAV, SFTP or S3 server. It needs an extra
  module OpenCrate offers to download. Moving to another place later brings your
  earlier backups with you. [Choose a service](app:settings/cloud)
- **Automatic backups:** once you've chosen where, OpenCrate backs up your
  libraries by itself when something changed (music joins after your first
  **Back up now**). Without internet it waits for the next start. An
  interrupted upload carries on without sending anything twice.
- **See what's in the cloud:** a cloud with a checkmark next to a library means
  it is backed up and unchanged. With iCloud Drive, only once iCloud has really
  uploaded it.
- **A warning when moving OpenCrate's data** into a synced folder, where a
  library in use can be damaged.
- **Mixer channel for each deck:** a **GAIN** knob (±12 dB), a level meter and
  an upright volume fader beside the deck, facing each other in the middle
  with two decks. They replace the sideways volume slider, and the player is
  no taller than before.
- **Limiter** (Settings → Audio, on by default): keeps the decks' output from
  distorting when it gets too loud. [Open Audio settings](app:settings/audio)
- **Peak level in dB** on each deck's channel (Settings → Player & mixer). [Open Player settings](app:settings/player)
- **No more clicks in the player:** play, pause, cue, jumping and moving the
  volume or gain now fade over a few milliseconds.

### Changed
- **First-start setup asks more:** whose cues and beatgrids to use, the BPM
  range, the player, cloud backup and updates. Settings → General → **Run setup
  again** shows them too. [Run setup now](app:setup)
- **Quitting while OpenCrate is working** (a sync, backup, copy or other change)
  now asks first.
- **Warnings and confirmations** look like the rest of OpenCrate instead of
  the system's pop-ups.
- **Importing** is now one dropdown with an **Import** button, in place of the
  separate buttons.
- **Sync:** after **Preview changes**, the same button turns into **Sync now**
  in another colour, so it's clear nothing is written until you press it.

### Fixed
- **Cues, loops and beatgrids on MP3s are no longer late in OpenCrate's
  player.** On many MP3s they played and showed 25 or 50 ms after the sound.
  Your saved positions and your Rekordbox and Engine DJ libraries are not
  changed.
- **Beatgrids OpenCrate analyses** on those MP3s are placed correctly, in
  OpenCrate and in Rekordbox.
- **Check older work on those MP3s:** grids OpenCrate analysed, and cues and
  loops you set in OpenCrate's player, before this version were saved 25 or
  50 ms early. They now show early in the player (as they already did in
  Rekordbox). Analyse the track again, or set the cue again.
- Tracks from an Engine DJ USB stick now get the same MP3 timing correction in
  the player as tracks from your Engine DJ library.

## 0.1.30

### New
- **Softer look for controls:** checkboxes, radio buttons and sliders follow the
  theme's accent colour (with a tick that stays readable on light accents), and
  the main buttons use a slightly muted version of it instead of the full,
  bright colour, and all buttons are a little smaller with regular-weight text.
- **Theme: Match OS theme.** Light or dark as your computer is set, and it
  changes along with it. It is also a step in the first-start setup.
- **Deck EQ knobs run low to high:** LOW is now on the left and HI on the right (they were the other way round). What each knob does is unchanged.
- **More preferences, like Engine DJ's:** Settings → **Analysis** has a BPM
  range, key notation (Sharps, Flats, Open Key or Camelot) and **Find missing
  keys**. Settings → **Audio → Sound format** sets sample rate, buffer size
  and output channel pair. Settings → **Player & mixer → Playback** sets where
  a loaded track starts, the sync mode (Bar / Beat / Tempo) and sync button,
  quantize for new cues and loops, static or dynamic time, and the waveform
  zoom. Settings → **Library** chooses whether to show and sync hot cues,
  memory cues or both.
- **Comment column:** the track list can show each song's comment (right-click
  the column headers → Comment), and you can edit it in place like title or
  artist.
- **Your own tags:** right-click songs → **Tags ▸** to tick tags (or make a
  new one). A tag belongs to the song, so it shows in Rekordbox, Engine DJ and
  OpenCrate's own library alike. Type `#tagname` in the search box to find
  songs with a tag. Rename or delete tags in Settings → Tags. The Tags column
  in the track list is hidden at first (right-click the headers). Tags live in
  OpenCrate only for now: they aren't written into Rekordbox, Engine DJ or
  your files. When OpenCrate converts or relinks a song, its tags follow the
  new file, and the **Edit info…** dialog has a Tags row.
- **Smart playlists:** right-click a library → **New smart playlist…** and
  set rules (tag, BPM, key, rating, genre, year, date added, comment, in a
  playlist, …) matching all or any. The playlist fills itself, always up to
  date, with a live "N songs match" while you edit, suggestions for genre,
  artist, album and label values, and the song count in the sidebar.
- **Tidy → Files → Duplicates** finds audio files that are exact copies of each
  other (like `Song.aiff` and `Song-1.aiff`) across Rekordbox, Engine DJ and
  OpenCrate, shows which copy stays, and removes the extras from OpenCrate's
  library and, following the "Changes go to" switches, Engine DJ's and
  Rekordbox's: their playlist places, rating (and for OpenCrate and Engine DJ
  cues and tags) move to the copy that stays, and files no library lists any
  more go to the Trash. In Rekordbox the extra tracks themselves stay in the
  collection for now. **Undo last removal** restores the libraries.
- **Fake lossless check** (part of Tidy → Files → Health): finds
  FLAC, WAV and AIFF files whose sound stops at a sharp cutoff, the sign of an
  MP3 saved as lossless, and says what it looks like ("about 128 kbps MP3").
  It only reads files.
- **Tidy asks less when your libraries are kept in step:** with *Keep
  everything in step* on (and Rekordbox and Engine DJ both switched on for
  Tidy's changes), there is no library to choose and no tick boxes: Tidy works
  on everything and one line says so.
- **First-start setup:** on a new install, a short pop-up walks through six
  choices (one library or separate ones, file backups, automatic analysis and
  key notation, default conversion format, theme, track list size with a
  preview), each with a
  recommended pick already selected. Skip it any time; Settings → General →
  *Run setup again* shows it again. Existing installs don't get it by themselves.
- **Tidy is easier to find your way around:** instead of ten tabs, its tools
  are listed on the left in three groups, each with a line saying what it
  does: Tags (Smart fixes, Genres & artists, Find tags online), Files (Health,
  Duplicates, Moved files, Artwork) and USB stick. Drag the list's edge to
  change its width.

### Fixed
- **Dropdowns open in one place:** every dropdown menu now opens directly below its
  control, as wide as it, with the current choice ticked (the system's own popup
  jumped around depending on the choice).
- **Missing covers and Tag lookup lists:** a song that OpenCrate's library lists
  more than once no longer breaks the list (it stayed empty and the other parts
  of the screen stopped responding). Each file is listed once.

## 0.1.29

### New
- **Tidy → Moved files** finds songs whose audio file was moved or renamed
  and points OpenCrate, Rekordbox and Engine DJ at the new place, keeping
  cues, grids, ratings and playlists. Only matches OpenCrate is sure of
  (same size and length) are ticked; the rest you check or choose. Backed up
  first, and undoable.
- **New playlist from selection:** right-click one or more tracks →
  **Add to playlist ▸ → New playlist from track…** asks for a name and makes
  the playlist with those tracks in it.
- **Loops come back from Engine DJ too:** with Two-way sync, loops you
  changed in Engine DJ are copied into Rekordbox as hot loops on the same pad
  (Rekordbox's memory loops stay).
- **Moved copies of a song are recognised** when syncing: a song that sits at a
  different path in another library (for example on a stick) is linked to the
  same song when exactly one song fits, so it isn't treated as a new one.
- **A new app icon:** a vinyl record as the O and a pair of DJ headphones as
  the C. **Settings → Appearance → App icon** lets you pick a background from
  27 choices (dark, white, pastel, bright and gradients).
- **Tidy → Artwork has three parts** (Missing covers, Shrink covers, Undo)
  with one list and one main button each, instead of two long lists on one
  page. **Find covers** now lists the tracks without a cover and looks them
  up online in one step. The main buttons are highlighted and larger.

### Fixed
- **Tag lookup works like Artwork:** one **Find tags** button lists the
  tracks and looks them up online in one step.
- **One look for buttons everywhere.** Main buttons, secondary buttons and
  delete buttons now have the same size, shape and colour on every screen,
  and Artwork's parts use the same tab style as the rest of the app.
- **Every long task can be stopped from the status bar** (the ✕ at the bottom):
  looking up covers or tags, checking and applying covers, scans and previews
  in Tidy and Sync, and Convert. Stopping a read-only check just gives up
  waiting for it; changes to your files are only ever stopped between files.
- **Starting a task no longer moves the screen.** Progress is shown only in
  the status bar at the bottom (with its ✕), not in extra bars on the page.
  Tidy's tag writing lost its separate "Stop and undo" button: stop it with
  the ✕, and undo it from Backups if you want the files back.
- **Tabs keep working in the background.** Switching to another tab no longer
  stops what a tab was doing, and its progress is still there when you
  come back.
- **Settings → Analysis and Convert:** text that was squeezed into a narrow
  column now reads normally.

## 0.1.28

### Fixed
- **Convert tab: Scan now shows its results.** In 0.1.27 the scan ran but its
  results disappeared as soon as it finished.

## 0.1.27

### New
- **Convert audio files.** Select tracks and choose **Convert to AIFF** (the
  default format is set in Settings → Convert): it just runs, with progress
  and Cancel in the status bar. The Convert tab scans your whole library or
  chosen playlists, lists every file that can be converted, and converts
  them. Supported: FLAC, WAV, AIFF, Apple Lossless, AAC and MP3, with tags
  and artwork kept. The converter is built in. OpenCrate never upconverts: a
  lossy file can't become lossless or get a higher bit rate, and lossless
  files keep their bit depth. Originals are never changed or deleted.
- **Convert new songs automatically.** A new setting in Settings → Convert
  converts songs to your default format as you add them to OpenCrate (drag
  FLAC files into a playlist, say); they are then analysed as usual.
- **Switch to the converted file.** After converting, OpenCrate points the
  tracks in OpenCrate, Rekordbox and Engine DJ at the new files (cues,
  loops, grids, ratings and playlists are kept; each library is backed up
  first) and can undo it. Cue positions on converted MP3s haven't been
  checked on real players yet.

### Changed
- The installer is bigger (about 11 MB) because it now contains the audio
  converter.

## 0.1.26

### New
- **Tidy finds missing album art.** The new Artwork section lists tracks whose
  file has no cover and searches iTunes, MusicBrainz and the Cover Art
  Archive for it by artist and title. Sure matches (**Exact**) are ticked,
  uncertain ones (**Maybe**) wait for you. Covers are shrunk to a baseline
  JPEG of at most 800 pixels and embedded in the file; each file is backed
  up first and every change can be undone. Engine DJ's library is updated
  too. For Rekordbox, select the tracks and choose Reload Tag to show the
  new cover (tested for tracks that had none; replacing an existing cover
  isn't confirmed yet). Only artist and title text is sent online.
- **Review artwork comfortably.** One scrollable list (Maybe first, then Exact,
  then not found; sortable by name or date added), live progress with Stop, a
  big preview of the cover beside the list, an option to tick the uncertain
  matches too, and a per-track "Search for…" for bootlegs.
- **Analyse several songs at once** (Settings → Analysis → Songs analysed at
  once). The starting value and the limit follow your computer's fast cores and
  memory (2 on a 4-fast-core Mac with 16 GB; more on bigger chips, fewer on
  small laptops), and fewer are used if memory is short. Two at once is about
  1.5× faster and four about 2×, at about 0.8 GB of memory each.
- **Tag lookup** (Tidy → Tag lookup) fills in album, year, label and genre
  from iTunes, Discogs and MusicBrainz. Only empty fields are filled by
  default, titles and artists are never touched, nothing is cleared, and you
  see every field before applying (undo in Backups).
- **Tidy works on OpenCrate's own library**, the default on every tab (Smart
  fixes, Genres, Artists, Health, Artwork, Tag lookup), or on a Rekordbox or
  Engine DJ library as before. Undo restores OpenCrate's own library too.
- **Faster Health check** (uses all CPU cores), and a **Stop** button while
  covers are being applied or shrunk.
- **Delete backups to free space.** The Backups tab shows each backup's size
  and the total, and lets you delete library backups and undo records (after
  asking), or keep only the newest few. Tidy and artwork changes now also trim
  old library backups like other changes do.
- **More places to find covers.** Artwork lookup now also checks your own
  computer first (a cover picture in the album folder, other tracks of the same
  album, Rekordbox's and Engine DJ's own copies), then iTunes, Deezer, Discogs
  (with your own free token, in Settings) and MusicBrainz. Each cover says
  where it came from. This computer, iTunes and Deezer are on by default (the
  fast ones); Discogs and MusicBrainz are slower, so you switch them on. Four
  tracks are looked up at once, and the screen shows what each source matched.
- **Add artwork found online without asking** (Settings, Tidy & backups): off
  by default; adds only Exact matches by itself, still backed up and
  undoable.
- **Shrink artwork** replaces covers that are too big, PNG, CMYK or
  progressive with a small baseline JPEG that players can read. It only ticks
  the ones that really get smaller or that players can't show; the rest are
  listed, unticked, with the reason.

## 0.1.25

### Fixed
- **OpenCrate no longer freezes at startup.** 0.1.24 could get stuck on
  "Checking Rekordbox and Engine DJ for changes…" and stop responding (the
  library stayed busy forever). Fixed. If your copy of 0.1.24 is stuck, quit
  it and install 0.1.25.

## 0.1.24

### New
- **OpenCrate passes its playlist changes on to Rekordbox and Engine DJ.** Once
  you use OpenCrate as your main library, a new playlist or folder, a rename,
  a move, songs added or removed, or a new order made in OpenCrate are written
  into both apps by themselves, with a backup first. If an app is open the
  change waits and is written when it closes. Deleting a playlist is never
  passed on unless you turn on **Mirror deletions too** (Settings → Sync →
  Passing changes on): then a playlist or folder you delete in OpenCrate is
  deleted in both apps as well (songs are never deleted there). Switch the
  passing off in the same place. Star ratings, track info (title, artist,
  genre …), cues, loops and beatgrids you change in OpenCrate are passed on
  the same way once you've made OpenCrate your main library. If Rekordbox or
  Engine DJ is open, they wait and are written when it closes.
  Playlist changes made in Rekordbox or Engine DJ come back too: when you close
  the app (and when OpenCrate starts), new playlists and added songs are taken
  into OpenCrate, and with **Mirror deletions too** deleted playlists and
  removed songs follow as well. The other app gets them from OpenCrate.
  Changes from before you made OpenCrate your main library aren't compared.
  The same goes for the data of your songs: star ratings, track info, cues,
  loops and beatgrids changed in Rekordbox or Engine DJ come into OpenCrate
  and on to the other app, the order of songs in a playlist follows, and songs
  you add there come in too. If OpenCrate has a change of its own waiting for
  a song, that change goes first. **Settings → Sync → Keep everything in step**
  switches all of this on or off in one go; the single options below it stay
  available, and with them off your libraries stay apart until you sync by
  hand.

- **Sync from OpenCrate into Engine DJ.** In Sync → Libraries, **From** now
  also offers OpenCrate's own library: its songs, playlists and the cues,
  loops and grids each song uses go into Engine DJ with the usual preview,
  backup and Undo, and Engine DJ then counts as in step with OpenCrate
  (syncing again only passes on what changed).

- **Sync from OpenCrate into Rekordbox.** Pick OpenCrate as **From** and
  Rekordbox as **To**: songs Rekordbox doesn't have are added, and OpenCrate's
  playlists and their songs are merged in, with a preview, a backup first and
  Undo. Merge only adds; **Rewrite** makes Rekordbox's playlists match OpenCrate's
  exactly (playlists, folders and entries OpenCrate lacks are removed, with a
  warning; songs stay). New songs come in with
  their tags and rating, not analysed: Rekordbox makes the BPM, grid and
  waveform when you analyse them there. Rekordbox must be closed.

### Fixed
- **Drag and drop lands where you point.** Moving tracks inside a playlist
  follows the pointer: the top half of a row puts them above it, the bottom
  half below, and the line shows exactly where they'll go. Playlists and
  folders in the sidebar can now go above or below any other (not only
  below), and into a folder when you drop on its middle.
- **Exporting to a stick after removing playlists or songs in Rekordbox** no
  longer refuses outright when a playlist the stick keeps holds songs that
  aren't in your library any more. The preview names those playlists and
  how many songs each would lose, and a tick box lets the export go ahead
  (the music files stay on the stick); untick it to import them first.
- **Right-click → Add to playlist** now shows the result at once: the playlist's
  count in the sidebar and the open list update when it's saved (dragging
  already did).

## 0.1.23

### New
- **Remote library (experimental, test it).** Settings → Remote library lets
  Denon / Engine OS players on the same network browse and play the songs in
  OpenCrate's own library, like Engine DJ's Engine Remote Library, without a
  USB stick. A player asks to connect and you confirm in OpenCrate. It only
  shares while Engine DJ is closed.
  - The player shows your playlists, the whole collection, search, artwork,
    and each track's cues, loops and beatgrid, and plays the music.
  - Changes you make in OpenCrate (titles, playlists, ratings, cues, loops,
    grids) show on a connected player within a second or two.
  - Hot cues, saved loops and beatgrid edits you make on the player are saved
    in OpenCrate, and the cues or grid it had before stay in Versions. Star
    ratings go one way only: players don't report them.
  - Hot cues and saved loops you make in OpenCrate's deck are named
    "Cue 1" / "Loop 1" like on a player.
  - The player lists OpenCrate by a short name such as "MacBook of Dennis".
  - Tested with a Denon SC6000 and Engine DJ 5.1 only; other players may
    behave differently. Please report what you find.

### Changed
- **Accent colour.** Settings → Appearance lets you pick any colour for the
  highlight with a colour wheel. The menus inside Sync, Tidy and Backups now
  look like the main tabs, with the same faint highlight.
- **The Players tab is now Sync → Player Preferences.** The settings a DJ
  player reads from a stick sit next to exporting to one.

## 0.1.22

### New
- **Edit a track's info.** Click a selected track's title, artist, album, genre, label or year again to edit it right in the list (Enter saves, Esc cancels), or right-click a track → **Edit info…** to change its
  title, artist, album, genre, label, remixer, year or comment; select
  several tracks to change a field on all of them. It's written into the
  audio file, Engine DJ and Rekordbox (like Tidy's fixes, with backups you
  can undo from the Backups tab) and into OpenCrate's own library.
- **Export to a USB stick from OpenCrate's own library.** Sync → USB stick →
  Export to stick now takes the playlists, tags, cues, loops and beatgrids
  (including the ones you edited in OpenCrate) from OpenCrate, for Rekordbox
  and/or Engine DJ. Rekordbox's library is still available as the source.
- **Export to a completely fresh USB stick, also for Engine DJ.** A stick
  without an Engine DJ library now gets a new one when you export (before,
  Engine DJ had to set it up first). You can still let Engine DJ do that.
- **Engine DJ no longer re-analyses songs OpenCrate wrote.** OpenCrate now
  makes Engine's overview waveforms (the database entry and the coloured
  file Denon players draw) when it analyses a song (or when it writes the
  song to Engine DJ), and marks the song analysed, so a Denon player or
  Engine DJ doesn't analyse it again. Songs already in an Engine library or
  on a stick that lack one get it on the next sync or export (the preview
  says how many).
- **Progress with a percentage in the status bar** (analysis, writing tags,
  exporting to a stick) instead of a spinner.
- **Export shows progress while it makes Engine DJ waveforms** ("Engine DJ
  waveforms · 120 / 747"), and keeps each waveform in OpenCrate's library, so
  the next export to Engine DJ skips that work.
- **Choose the player preferences for an Engine DJ stick.** The export screen
  has a **Player preferences (Engine DJ)** menu: **Keep the stick's own** (the
  default, an export never changes them) or one of Engine DJ's profiles from
  this computer, which is put on the stick (the old file is backed up first).
- **A warning before exporting songs that aren't analysed yet.** The Preview
  lists them and has an **Analyse now** button. Export can also wait for the
  analysis by itself (Settings → Sync → Wait for analysis before exporting to
  a stick, on by default).

### Fixed
- A stick export to Engine DJ now also updates the title, artist, album,
  genre, label, remixer, year, comment and rating of songs already on the
  stick when you changed them on the computer. Before, only new songs were
  written, so an edit reached Rekordbox but not Engine DJ. The Preview says
  how many songs get updated.

## 0.1.21

### New
- **Use OpenCrate as your main library** (Settings → Sync → Main library).
  OpenCrate copies your whole Rekordbox and Engine DJ libraries into its own
  library and remembers which song is which in each, as the first step towards
  keeping all your libraries in step from OpenCrate. Your libraries aren't
  changed.

### Fixed
- Star ratings now save in OpenCrate's own library (they weren't kept
  before, and the rating reverted).
- The song count and track list for OpenCrate's own library now update right
  after an import or sync, not only after a restart.
- Exporting to a USB stick now stops, instead of removing songs, when a playlist
  already on the stick has songs that aren't in this computer's library. It
  names those playlists; import them from the stick first, then export again.

## 0.1.20

### New
- **Import Rekordbox and Engine DJ libraries into OpenCrate.** Sync →
  Libraries: *To* OpenCrate, then tick the libraries on this computer. Adds the
  songs and playlists OpenCrate doesn't have (where their files are: nothing is
  copied or moved) and keeps every library's cues, loops, grid and info for each
  song, so you can switch between them. Which one songs use follows your
  Settings; tempo, key and rating are filled in where empty; Rekordbox's own
  sampler files can be left out. Only adds; the libraries aren't changed.

## 0.1.19

### New
- **Tracks added from a USB stick are copied to your computer.** Adding a
  stick's tracks to one of OpenCrate's own playlists now copies their audio
  into an import folder (Settings → General → Music from USB sticks; by
  default `OpenCrate` inside your Music folder) instead of pointing at the
  stick, which stopped working once it was unplugged. Music already on your
  computer is never copied or moved.
- **Import from stick into OpenCrate:** Sync → USB stick → Import from
  stick can now import into OpenCrate's own library, bringing the
  playlists and copying the audio of tracks only the stick has into your
  import folder.
- **Import from stick reads all of a stick's libraries at once.** OneLibrary,
  Device Library and Engine DJ are ticked together; the same song in several
  libraries counts once (songs are recognised by their audio, not their file
  names), playlists show which libraries have them, and a summary says how
  many songs are new, already in OpenCrate or already on your computer (those
  are used where they are, never copied). Songs that are on the stick more
  than once are listed as a warning.
- **OpenCrate keeps every library's cues, loops, beatgrids and track info
  for a song,** from Rekordbox, Engine DJ and each stick, and remembers where
  each came from. Choose which to use in Settings → General → Cues, grids and
  track info (Rekordbox's, Engine DJ's, or OpenCrate's own; the stick's or
  this computer's version). Nothing is ever thrown away or overwritten.
- **Choose which library's cues and grid a song uses.** Right-click a song
  in OpenCrate's own library → Cues & grid versions…: pick OpenCrate's own,
  Rekordbox's, Engine DJ's or a stick's version. Nothing is deleted.
- **See and batch-change which library's cues and grid are used.** A new
  Cues/Grid column in the track list shows RB, EDJ or OC for each song, and
  right-clicking several selected tracks (such as a whole playlist) → Cues &
  grid versions… lets you switch them all at once.
- **Merge duplicate songs.** Right-click → Merge duplicate songs… finds songs
  OpenCrate holds more than once and merges them into one: playlists and all
  versions are kept, audio files are never touched.
- **Stick libraries now show their cues, loops and beatgrids** (read from the
  stick's analysis files), not only their playlists.
- **A stick's two Rekordbox databases are listed separately,** as in
  Rekordbox: *OneLibrary* (newer players) and *Device Library* (older
  players), so you can tell what each will show. Import from stick lets you
  pick either.
- **Fixed:** a stick synced by Rekordbox 7 could show fewer tracks and
  older playlists in OpenCrate, because its newest changes sit in a side
  file OpenCrate didn't read.

## 0.1.18

### New
- **Players tab:** edit the settings a CDJ / XDJ takes from a USB stick
  (Rekordbox's My Settings: quantize, auto cue, sync, tempo range,
  brightness, mixer curves and more), reset them to Rekordbox's defaults or
  copy them from another stick. The old files are backed up first. For a
  stick there are also pages for the Category, Sort, Column and Color
  menus a player shows (both stick formats are kept in step).
- **Engine DJ profiles in the Players tab:** edit the profile on an Engine
  DJ stick (sync, quantize, speed range, waveform style, colours...), put
  one of Engine DJ's profiles from this computer on the stick, or save the
  stick's settings as a new profile. The old file is backed up first.
  Settings → Appearance can switch the page to Engine DJ's own look.
- **Settings → Analysis:** turn automatic analysis off (only right-click →
  Analyze then analyses), and optionally wait for the power adapter
  before analysing on battery.

### Fixed
- **Waveforms for Rekordbox sticks in the track list:** tracks on a stick
  now show their small waveform (from the stick's own analysis files).
- **Exporting to a stick no longer leaves tracks out** whose beatgrid
  changed since Rekordbox analysed them (or that Rekordbox never
  analysed): their waveform and grid are made from the audio.

## 0.1.17

### New
- **Stop analysis:** an ✕ next to the analysis progress in the status
  bar stops it (after the track in progress). Right-click → Analyze
  queues tracks again.
- **⌘A / Ctrl+A selects all tracks** in the open list (it used to
  select the whole window).
- **Track list waveform settings** (Settings → Appearance): show the
  waveform behind the title or in its own column, in Blue, Tri-band or
  RGB like the decks, as a full or half waveform. OpenCrate reads your
  Rekordbox and Engine DJ libraries once more after the update to get
  the colour data.
- **Waveform in the track list for tracks you add to OpenCrate:** the
  small waveform behind the title (until now only tracks from Rekordbox
  or Engine DJ had one) is drawn when OpenCrate analyses the track. Tracks
  analysed earlier get it with right-click → **Analyze**.
- **Analysis finds the key too:** tracks you add to OpenCrate get a
  musical key along with their tempo and beatgrid (shown in the Key
  column). A key already in the file's tags is left alone. Tracks
  analysed before this update get one when you right-click → **Analyze**.
- **Remove tracks from OpenCrate's own library:** select them and press ⌫,
  or right-click → **Remove from library**. OpenCrate asks first; the
  tracks also leave its playlists, and your music files are never deleted.

## 0.1.16

### New
- **Tracks you add to OpenCrate's own library are analysed:** in the
  background, one at a time, OpenCrate finds each track's tempo and a
  beatgrid (with the bars marked), shown in the track list and the
  player. Right-click a track → **Analyze** to redo it. The analysis part
  comes with the app (the download is a bit bigger, about 23 MB instead
  of 9 MB).

### Fixes
- Adding music to OpenCrate (files, folders, or dragging them in) no
  longer freezes the app. Behind the scenes it kept trying to analyse the
  new tracks over and over, thousands of times a second, even though the
  analysis part can't be installed yet.

## 0.1.15

### New
- **OpenCrate's own library:** it's always in the sidebar. Use its **+**
  (or right-click) to make playlists and folders and to add music from
  your computer (files, folders, or folders as playlists), without
  Rekordbox or Engine DJ. Your files are only read, never changed. These
  tracks can be browsed, searched and played; analysing them and sending
  them to your DJ apps comes in the next versions.
- **Choose where OpenCrate keeps its data** (Settings → General): move
  its library, backups and modules to another folder or drive. The copy
  is checked first, the old folder is left alone, and if the folder is
  missing at startup (an unplugged drive) OpenCrate tells you instead of
  opening an older copy.
- **Add to playlist:** right-click a track (or several selected tracks)
  and choose **Add to playlist ▸** to pick a playlist from the library
  you're viewing, with folders as submenus. Tracks already in the playlist
  aren't added twice. Saved like every playlist edit, with a backup first.

### Fixes
- Dragging inside OpenCrate (tracks onto playlists and decks, reordering
  playlists and columns) now works the same way on every system and
  scrolls the list when you drag near its edge; press Esc to cancel a
  drag. This also lets you drag music files and folders in from Finder or
  Explorer, onto an OpenCrate playlist or the library in the sidebar.
- Dragging tracks from the Rekordbox or Engine DJ library onto an
  OpenCrate playlist now adds them (they were counted, then vanished).
- A track loaded into a deck is now always cued at its cue point (or where
  the sound starts): the playhead could stay at 0:00, with seconds of
  silence before the cue.
- **Beatgrids with tempo changes** (Rekordbox's dynamic analysis) now
  follow Rekordbox's beats exactly: no more doubled downbeat lines or
  bars counted wrong in the player, and the grid that goes to Engine DJ
  matches. Tracks you've already imported show it right away; the beats
  themselves line up after the next import of your Rekordbox library.
- **More exact beatgrids from Rekordbox:** on long tracks Rekordbox's
  rounded tempo let the grid drift up to 26 ms by the end (in OpenCrate
  and in what went to Engine DJ). Grids now stay within 2 ms of
  Rekordbox's beats. The next sync updates those tracks' grids in Engine
  DJ (about one in five tracks; backed up first, as always).

### Changes
- **Rekordbox is your primary library by default** when you have both
  Rekordbox and Engine DJ: playlists you make, fill or empty, ratings and
  cue / grid edits in OpenCrate's Rekordbox library now go into Engine DJ
  too, without a sync. Before, they waited for a sync, and removals never
  arrived (sync adds, it doesn't remove). Choose another library or
  **None** in Settings → Sync.

## 0.1.14

### New
- **Krate is now OpenCrate.** Same app, new name: your libraries,
  settings and backups stay as they are, and updates keep coming in as
  before. Downloads are at github.com/WhatMeansGithub/OpenCrate-releases.
- **Cue, loop and grid edits save themselves:** changes you make in the
  player go into your DJ library a moment later (backed up first; if the
  app is open, as soon as you close it), into the other libraries too if
  it's the primary library. Sync → Cue & grid edits is gone; the deck's
  EDITED tag now means "not in your DJ library yet".
- **Delete key:** in a playlist, **Delete** (or Backspace) removes the
  selected tracks after asking; **⌘-Delete** (Ctrl-Delete on Windows)
  removes them at once, as in Rekordbox. The same keys delete the
  selected playlist in the sidebar.
- **Tidy → Smart fixes → Repair broken dates:** finds files whose date tag
  apps can't read (e.g. a year written "25-08-2017", which Rekordbox shows
  as 25 and which hid the file's artwork) and puts the year (2017) into
  the file and your libraries. As with every fix, you see it first, the
  file is backed up and you can undo it.

### Fixes
- **Album art in Engine DJ:** tracks OpenCrate adds to Engine DJ (on your
  computer and on USB sticks) now get the cover from their audio file, so
  it shows in Engine DJ and on Denon players. Tracks OpenCrate added before
  without one get it with the next sync (the preview says how many).
- **USB sticks stay consistent with Rekordbox and Engine DJ.** Exports
  now mark the stick as your Rekordbox library's and keep each track's
  and playlist's number from the last export, so Rekordbox recognises its
  own tracks (it used to copy them again, and could crash), and the
  players' history keeps pointing at the right tracks.
- **No more duplicates in Engine DJ on the stick:** songs Engine DJ
  already has there (from its own export or its import of the Rekordbox
  export) are reused instead of added again, and aren't copied again.
  The preview now counts only the tracks that are really new.
- After exporting to a stick or ejecting it, the sidebar shows the
  stick's new contents straight away.
- **Sync in the player:** a synced deck takes its tempo from the track's
  typical beat, not the single beat under the playhead, so one odd beat
  (for example after moving beat 1) no longer sends it to a wrong tempo
  (a 132 BPM track jumped to 181 BPM) or makes the decks drift apart.
- **Downbeats are easier to see:** beat 1 of each bar is a solid red line
  with a marker at the top of the waveform.

## 0.1.13

### New
- **Select several tracks:** ⌘-click (Ctrl-click on Windows) and
  Shift-click. Rate, remove, drag onto a playlist or reorder them all at
  once.
- **Played tracks are marked:** tracks you've played in Krate's player
  show in green in the track list (amber in the Winamp theme) until you
  quit Krate.

### Fixes
- Editing playlists feels instant: creating, renaming, moving, deleting
  and reordering show straight away and are saved in the background
  (backed up first, in the order you made them). If a save fails, Krate
  says so and shows the playlists as they really are.
- A plugged-in USB stick shows in the sidebar within about a second, and
  Krate no longer checks the drives over and over while nothing changes.

## 0.1.12

### New
- **Your USB sticks in the sidebar:** a plugged-in stick shows under
  **Devices** with its free space and an eject button; browse its
  Rekordbox and Engine DJ playlists like a library.
- **Import playlists from a stick** (Sync → USB stick → Import from
  stick): a stick's playlists go into Rekordbox or Engine DJ on this
  computer, matched to the music you already have. Only adds; nothing is
  removed.
- **See what the export is doing:** the track being written and its
  playlists, whether it was copied or already on the stick, the transfer
  speed and time left, and a percentage in the progress bar.
- **New export screen:** your playlists on the left, the drives with their
  free space and eject buttons on the right, and how much you've selected
  along the bottom, with a big **Export to stick / Import from stick**
  switch and an **All playlists** tick box.
- **Clearer sub-menus:** the choices in Sync, Tidy, Backups and the player
  look like buttons, and the one you're on is filled in.

### Fixes
- Exporting no longer says it will remove your other playlists from a
  stick whose playlists sit in different folders than on your computer
  (for example without the "Imported Playlists" folder).
- A playlist whose name ends in a space no longer breaks the export.
- The export preview says clearly that nothing is written until you click
  **Export to *stick***.

## 0.1.11

### New
- **USB stick export for Engine DJ too:** choose Rekordbox, Engine DJ or
  both. Engine DJ gets the same playlists in the stick's Engine library,
  using the same music files on the stick.
- **Eject the stick** from Krate after an export (or any time, next to its
  name), so it can be unplugged safely.

## 0.1.10

### New
- **Export to a USB stick** (Sync → USB stick): playlists from Rekordbox's
  library go onto a stick with their music, cues, loops and grids, for
  older and newer Pioneer players alike. Playlists already on the stick
  stay, and its previous database is backed up first.

### Fixes
- Krate opens nearly full screen the first time, and after that at the
  size and place you left it (maximized, too).
- "Updating libraries…" no longer squeezes in next to the import buttons;
  what Krate is doing shows in the status bar only.

## 0.1.9

### New
- **Edit playlists in Krate:** create playlists and folders, rename and
  delete them, drag tracks onto a playlist and remove them again, in
  Rekordbox's library or Engine DJ (hover for **+**, or right-click in
  the sidebar). Drag playlists and folders to reorganise them, and drag
  tracks to reorder a playlist.
- **Playlists in two-way sync:** playlists you make, fill, reorder or
  rename in Engine DJ now come back to Rekordbox when you sync.
- **Star ratings:** click the stars in the track list, or press 1–5 on the
  selected track. A rating is saved into the library you're viewing
  (backed up first); the others get it when you sync.
- **Primary library** (Settings → Sync): edits made in Krate in that
  library also go straight into your other libraries. With Rekordbox as
  the primary library you can also turn on **Sync automatically when
  Rekordbox closes**: Krate then keeps Engine DJ up to date by itself.
- **Undo a whole sync.** Sync → Recent syncs lists your last syncs;
  **Undo this sync** puts every library the most recent one wrote (Engine
  DJ, and Rekordbox with two-way) back as it was, in one step.

### Fixes
- Changes made in Rekordbox or Engine DJ while Krate is open now show up
  as soon as the app is closed, and re-importing a library always
  refreshes the list.

## 0.1.8

### New
- **Two-way sync.** Krate now remembers what Rekordbox and Engine DJ held
  after your last sync, and the next sync applies what you changed in
  either app since then: track info, ratings, cues and beatgrids go from
  Rekordbox to Engine DJ and back (loops one way for now). When the same
  track changed in both, the newest change wins; Settings → Sync can ask
  you instead.
- **Check USB stick** now also reads sticks that only have Rekordbox's
  database for older players (CDJ-2000NXS2, XDJ-XZ, CDJ-3000 before
  firmware 3.30), and warns when a stick's two Rekordbox databases list
  different playlists, so newer and older players would show different
  things.
- **Tidy → Smart fixes:** "Split artist out of the title" also removes the
  artist from titles that repeat it ("Cristina Lazic - Jumpin'" with
  artist Cristina Lazic → "Jumpin'"). New fix **Remove the label from
  titles**: "Jumpin' (Original Mix) - Bamboleo" → "Jumpin' (Original
  Mix)" when the end is the track's label.

### Fixes
- Syncing into a brand-new Engine DJ library (one Engine has just
  created, with no tracks yet) no longer stops with "FOREIGN KEY
  constraint failed".
- Hot cue colours saved to Rekordbox now arrive as the right colour, also
  on USB sticks you export. Krate's hot cue colours are now exactly
  Rekordbox's, and other colours get the nearest Rekordbox colour instead
  of green. Krate also shows all of Rekordbox's cue colours.

## 0.1.7

### Behind the scenes
- **Bug reports:** Krate keeps a log of what it did and of any errors.
  Settings → About → **Copy log** copies it for a report.
- **Modules:** Settings → Modules is where optional downloads (audio
  analysis, file conversion and the like) will appear. Each is signed by
  Krate and checked before it's installed. None are available yet.
- Tighter security: the window only runs Krate's own code.

### Player
- The frame rate meter sits next to the 1 deck / 2 decks buttons and counts
  both decks (it used to show only on deck A, so a playing deck B wasn't
  measured).

## 0.1.6

### Player
- **1 deck** fits all controls in one row, leaving more room for the
  library.
- Flatter player buttons with smaller corners and a little depth.
- **Smoother waveforms:** they now move at your screen's full rate (up to
  120 fps on ProMotion MacBooks, before 60). Settings → Player & mixer can
  cap the frame rate at 60 fps, with a separate cap on battery (60 fps by
  default), and show the frame rate on the waveform.
- Switching from 2 decks to 1 while deck B plays asks first, then stops
  deck B (it used to keep playing out of sight).
- **Loops:** IN / OUT, RELOOP / EXIT, auto loops from 1/4 to 32 beats with
  halve and double, all on the beat with quantize, seamless with Master
  Tempo.
- **CUES list:** every cue and saved loop of the track. Go to one, name it,
  change its colour or delete it, and save the deck's loop with the track.
- Saved loops are saved to Engine DJ and Rekordbox in Sync → Cue & grid
  edits, like cues.
- **Beatgrids edited in Krate can now be saved to Rekordbox** too (into
  its analysis files, exactly as Rekordbox saves a grid edit, backed up
  first).

### Other
- **Album art loads right away:** Krate keeps small copies of the covers
  instead of reading every audio file again at each start (the decks'
  covers too). Settings → Appearance → Album art shows the cache and can
  clear it, all of it or for chosen playlists.
- Tidy says so when the Rekordbox library uses Cloud Library Sync (changes
  then go to your other computers too).
- The battery is shown in the top right corner on laptops: charge, a bolt
  while charging or a plug on the adapter, and the time left on battery or
  until full.
- Updates come out for each system as soon as it's built, so Macs no
  longer wait for the Windows build. If you check for updates in between,
  Krate says the download for your computer isn't ready yet.

### Fixes
- The track list's column headings scroll sideways with the list, so they
  stay above their columns.
- Loading a new track into the master deck no longer changes the tempo of
  the synced deck: the master passes to the other deck first, as on CDJs.

## 0.1.5

### Cues and beatgrids
- **Set hot cues:** click an empty hot cue bar; right-click a hot cue to
  delete it, move it or change its colour.
- **Memory cues:** ◁ MEMORY ▷ stores, deletes and jumps between memory cues.
- **Quantize (Q):** new cues snap to the beat; hot cue jumps keep the beat.
- **Beatgrid editing (GRID):** move the grid, set the downbeat, change the
  tempo. Sync follows the edited grid.
- Edits are saved in Krate (marked **EDITED**, with an undo).
- **Sync → Cue & grid edits** lists every track you edited and shows what
  each would change in Engine DJ (or that it's up to date). Tick the tracks
  you want and save their hot cues and grids into your Engine library or an
  Engine USB drive, backed up first. The deck's **EDITED** menu takes you
  there.
- **Save to Rekordbox:** the same screen saves hot cues and memory cues into
  Rekordbox's library, backed up first (Rekordbox must be closed).
  Beatgrids follow in a later version. Cue colours other than green and
  orange are saved as Rekordbox's default green for now.

### Libraries
- New **Format** column in the track list (MP3, AIFF, WAV, …), plus
  **Bitrate** and **Label** columns you can turn on.
- Right-click the column headers to show or hide columns.
- The "… tracks" bar under the track list is gone (the sidebar shows the
  counts), leaving more room for tracks.
- When Krate starts, it looks for DJ libraries on this computer that
  aren't in Krate yet and offers to add them in a banner. **Not now** asks
  again next time; **Don't ask again** stops it for those libraries
  (undo in Settings → General).
- Imported libraries also update when you switch back to Krate's window,
  so changes made in Rekordbox or Engine DJ meanwhile show up.

### Fixes
- Tidy no longer overwrites edits made in Rekordbox or Engine DJ after its
  preview: such changes are left out and listed.
- On macOS Tahoe, the player's waveforms could fail to show, with the track
  overview filling the whole player. Fixed.
- The waveform colours chosen in Settings (Tri-band, RGB) now apply from
  the start, not only after visiting Settings.
- If the audio output doesn't start or stops, the player now says so
  (instead of showing "– BPM" and a frozen deck).

### Other
- The waveform colours moved to Settings → Player & mixer.
- Tidy's tabs have clearer names: **Health** (the text fixes) is now
  **Smart fixes**, and **Files** (the file checks) is now **Health**.
- **What's new** never pops up by itself any more: the update banner has a
  **See what's new** link, and after updating a small banner says so, with
  the same link. The notes link to the release on GitHub.
- The track list is a little more compact by default (24 px per track;
  adjust it in Settings → Appearance → Track list size).
- The sidebar keeps its open folders when you hide it or switch to another
  screen and back.
- After a library is re-imported (for example after Tidy), the sidebar
  shows its current playlists instead of the old ones.

## 0.1.4

### Library
- Resize columns by dragging the edge of their header, and move them by
  dragging the header. Right-click the headers for **Reset columns**.
- Column dividers in the header are easier to see.
- The sidebar can be made wider or narrower by dragging its edge, or hidden
  with **‹** (bring it back with the thin **›** strip).
- A playlist's track count now sits in front of its name, leaving more room
  for long names.

### Player
- The tempo fader looks and works like a deck's: a scale, a fader cap, a
  click into place at 0 % and a green light when it's there.
- The pitch bend buttons are labelled **SLOW** and **FAST**.
- Play starts instantly: ▶ and the hot cues react when pressed (not on
  release), and Master Tempo no longer adds a short silence at the start.

### Updates
- **What's new:** the update banner shows what changed before you install,
  and Krate shows it once after updating (also in Settings → About).

### Fixes
- **Minimize on other screens** is now on for everyone who hadn't chosen
  otherwise, as intended in 0.1.3.

## 0.1.3

- **Track list size:** a slider in Settings → Appearance makes rows smaller
  (more tracks on screen) or larger, with a preview.
- **Audio output:** choose where the decks play in Settings → Audio
  (speakers, headphones, an audio interface or controller).
- The player minimizes while Sync, Tidy, Backups or Settings is open.
- If your library was opened by a newer Krate, Krate asks you to update
  instead of quitting.

## 0.1.2

- **Two decks for mixing:** beat sync with a master deck, a phase meter,
  pitch bend, tempo fader, Master Tempo (keylock), key shift and key sync.
- **EQ modelled on real mixers:** Pioneer DJM-900NXS2, DJM-A9, DJM-V10,
  AlphaTheta Euphonia, Allen & Heath Xone:92 and Xone:96, as knobs or kill
  buttons.
- Load tracks by dragging them onto a deck, from the right-click menu, or
  by double-clicking.
- Waveforms in Blue, Tri-band or RGB; scratch by dragging the waveform;
  CDJ-style CUE; hot cues A–H.
- Album art in the track list and on the decks.
- The player can be minimized to one line.
- Small waveforms behind track titles.

## 0.1.1

- Krate updates itself: it tells you about new versions (or installs them
  automatically, if you prefer).
- Settings are grouped in a sidebar.
- The macOS download is no longer reported as damaged.

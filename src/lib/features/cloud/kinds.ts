// What can be backed up, as Settings → Cloud and the setup step name it.
import type { Choices, Kind } from "./api";

export const kinds: Record<Kind, { choice: keyof Choices; name: string; hint: string }> = {
  opencrate: {
    choice: "opencrate",
    name: "OpenCrate library",
    hint: "OpenCrate's playlists, cues, grids, tags and settings. Sign-in tokens are left out.",
  },
  rekordbox_db: {
    choice: "rekordbox",
    name: "Rekordbox library",
    hint: "Rekordbox's database (master.db). It may include your account details.",
  },
  engine_dj: { choice: "engine", name: "Engine DJ library", hint: "The databases of your Engine Library on this computer." },
  traktor: { choice: "traktor", name: "Traktor collection", hint: "Traktor's collection.nml: songs, playlists, cues, loops and beatgrids." },
  music: {
    choice: "music",
    name: "Music files",
    hint: "The audio files your libraries list, each once. The first upload can take hours; later ones send only new and changed files. Files that are only online aren't downloaded or copied.",
  },
  rekordbox_analysis: {
    choice: "analysis",
    name: "Rekordbox analysis files",
    hint: "Waveforms, beatgrids and artwork. Rekordbox keeps its beatgrids only here, so a backup without these can't bring grids back. The first upload is large; later ones send only what changed.",
  },
};

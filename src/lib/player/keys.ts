// Musical keys for key sync: parse the notations DJ apps use ("Am", "F#m",
// "Dbm", Camelot "8A", Open Key "1m"), shift them, and find the smallest
// shift that makes one key fit another (same key or its relative
// major/minor - the same Camelot number).

export interface Key {
  /** 0 = C, 1 = C#/Db, ... 11 = B. */
  pitch: number;
  minor: boolean;
  /** How the library wrote it, so shifted keys read the same way. */
  notation: "standard" | "camelot" | "open";
}

const NAMES = ["C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];
const LETTERS: Record<string, number> = { C: 0, D: 2, E: 4, F: 5, G: 7, A: 9, B: 11 };

const mod12 = (n: number) => ((n % 12) + 12) % 12;

/** Camelot number (1-12) of a key: C major = 8B, A minor = 8A. */
export function camelot(k: Pick<Key, "pitch" | "minor">): number {
  const major = k.minor ? mod12(k.pitch + 3) : k.pitch;
  return mod12(7 * major + 7) + 1;
}

/** The key with Camelot number `n` (1-12). */
function fromCamelot(n: number, minor: boolean): number {
  // Inverse of camelot(): 7 is its own inverse mod 12.
  const major = mod12(7 * (n - 8));
  return minor ? mod12(major - 3) : major;
}

export function parseKey(text: string | null | undefined): Key | null {
  const t = (text ?? "").trim();
  let m = /^(1[0-2]|[1-9])\s*([AB])$/i.exec(t);
  if (m) {
    const minor = m[2].toUpperCase() === "A";
    return { pitch: fromCamelot(+m[1], minor), minor, notation: "camelot" };
  }
  // Open Key: 1d = C major, 1m = A minor; Open Key n = Camelot n + 7.
  m = /^(1[0-2]|[1-9])\s*([dm])$/i.exec(t);
  if (m) {
    const minor = m[2].toLowerCase() === "m";
    return { pitch: fromCamelot(mod12(+m[1] + 6) + 1, minor), minor, notation: "open" };
  }
  m = /^([A-G])\s*([#♯b♭]?)\s*(m|min|minor|maj|major)?$/i.exec(t);
  if (m) {
    let pitch = LETTERS[m[1].toUpperCase()];
    if (m[2] === "#" || m[2] === "♯") pitch += 1;
    if (m[2] === "b" || m[2] === "♭") pitch -= 1;
    const q = (m[3] ?? "").toLowerCase();
    return { pitch: mod12(pitch), minor: q === "m" || q === "min" || q === "minor", notation: "standard" };
  }
  return null;
}

export function formatKey(k: Key): string {
  if (k.notation === "camelot") return `${camelot(k)}${k.minor ? "A" : "B"}`;
  if (k.notation === "open") return `${mod12(camelot(k) - 8) + 1}${k.minor ? "m" : "d"}`;
  return NAMES[k.pitch] + (k.minor ? "m" : "");
}

export function shiftKey(k: Key, semitones: number): Key {
  return { ...k, pitch: mod12(k.pitch + Math.round(semitones)) };
}

/** Smallest shift (-6..6 semitones) that puts `key` on `target`'s Camelot
 * number: the same key, or its relative major/minor. */
export function keySyncShift(key: Key, target: Key): number {
  const want = camelot(target);
  for (const s of [0, 1, -1, 2, -2, 3, -3, 4, -4, 5, -5, 6]) {
    if (camelot(shiftKey(key, s)) === want) return s;
  }
  return 0;
}

/** Pitch change in semitones from playing at `speed` without keylock. */
export const speedSemitones = (speed: number) => 12 * Math.log2(speed);

// Display-only key conversion (Settings → Analysis → Key notation).
// Stored keys are never changed: libraries write keys as "Am", "8A", "1m"...
// and this turns them into the notation the user prefers when shown.

export type KeyNotation = "original" | "sharps" | "flats" | "open" | "camelot";

const SHARPS = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const FLATS = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"];
const LETTERS: Record<string, number> = { C: 0, D: 2, E: 4, F: 5, G: 7, A: 9, B: 11 };

const mod12 = (n: number) => ((n % 12) + 12) % 12;

/** Camelot number (1-12) of a key: C major = 8B, A minor = 8A. */
function camelotNumber(pitch: number, minor: boolean): number {
  const major = minor ? mod12(pitch + 3) : pitch;
  return mod12(7 * major + 7) + 1;
}

/** Pitch (0 = C) of the major key with Camelot number `n`, or of its minor relative. */
function pitchOfCamelot(n: number, minor: boolean): number {
  const major = mod12(7 * (n - 8)); // 7 is its own inverse mod 12
  return minor ? mod12(major - 3) : major;
}

interface Parsed {
  pitch: number;
  minor: boolean;
}

function parse(text: string): Parsed | null {
  const t = text.trim();
  let m = /^(1[0-2]|[1-9])\s*([AB])$/i.exec(t);
  if (m) {
    const minor = m[2].toUpperCase() === "A";
    return { pitch: pitchOfCamelot(+m[1], minor), minor };
  }
  // Open Key: 1d = C major, 1m = A minor; Open Key n = Camelot n - 7 (mod 12).
  m = /^(1[0-2]|[1-9])\s*([dm])$/i.exec(t);
  if (m) {
    const minor = m[2].toLowerCase() === "m";
    return { pitch: pitchOfCamelot(mod12(+m[1] + 6) + 1, minor), minor };
  }
  m = /^([A-G])\s*([#♯b♭]?)\s*(m|min|minor|maj|major)?$/i.exec(t);
  if (m) {
    let pitch = LETTERS[m[1].toUpperCase()];
    if (m[2] === "#" || m[2] === "♯") pitch += 1;
    if (m[2] === "b" || m[2] === "♭") pitch -= 1;
    const q = (m[3] ?? "").toLowerCase();
    return { pitch: mod12(pitch), minor: q === "m" || q === "min" || q === "minor" };
  }
  return null;
}

/** `key` as stored, shown in `notation`. Unknown text and "original" come back unchanged. */
export function displayKey(key: string | null | undefined, notation: KeyNotation | string): string {
  const text = key ?? "";
  if (!text || notation === "original") return text;
  const k = parse(text);
  if (!k) return text;
  switch (notation) {
    case "sharps":
      return SHARPS[k.pitch] + (k.minor ? "m" : "");
    case "flats":
      return FLATS[k.pitch] + (k.minor ? "m" : "");
    case "camelot":
      return `${camelotNumber(k.pitch, k.minor)}${k.minor ? "A" : "B"}`;
    case "open":
      return `${mod12(camelotNumber(k.pitch, k.minor) - 8) + 1}${k.minor ? "m" : "d"}`;
    default:
      return text;
  }
}

/** Self-check of the conversion table (cheap; run from a console or a test runner). */
export function selfTest(): string[] {
  const cases: [string, KeyNotation, string][] = [
    ["Am", "camelot", "8A"],
    ["C", "camelot", "8B"],
    ["8A", "open", "1m"],
    ["C", "open", "1d"],
    ["1m", "sharps", "Am"],
    ["F#m", "flats", "Gbm"],
    ["Db", "sharps", "C#"],
    ["12B", "sharps", "E"],
    ["Bbm", "camelot", "3A"],
    ["Am", "original", "Am"],
    ["junk", "camelot", "junk"],
  ];
  return cases
    .map(([i, n, want]) => [i, n, want, displayKey(i, n)] as const)
    .filter(([, , want, got]) => want !== got)
    .map(([i, n, want, got]) => `${i} -> ${n}: wanted ${want}, got ${got}`);
}

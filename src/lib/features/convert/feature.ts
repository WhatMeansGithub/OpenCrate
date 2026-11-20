// The Convert feature (always on): convert tracks to another audio format
// with FFmpeg, keeping the originals. The track list's "Convert to <format>"
// action runs straight away; the Convert tab scans a library or playlists.
import { addTrackActions } from "$lib/features/library/actions";
import type { FeatureUI } from "$lib/features/types";
import { flash, progressOf, setBackgroundActivity } from "$lib/status.svelte";
import ConvertTab from "./ConvertTab.svelte";
import ConvertSettings from "./ConvertSettings.svelte";
import SetupConvert from "./SetupConvert.svelte";
import { convertCancel, convertRun, convertSettings, FORMATS, onAutoConvertProgress, onConvertProgress, type ConvertRunResult, type ConvertSettings as Cfg } from "./api";

let format: Cfg["format"] = "flac";
let busy = false;

const formatName = () => FORMATS.find((f) => f.id === format)?.label.split(" ")[0] ?? format.toUpperCase();

/** The summary line shown after a run ("Converted 3, skipped 1: ..."). */
export function summarise(r: ConvertRunResult): string {
  const ok = r.rows.filter((x) => x.ok);
  const bad = r.rows.filter((x) => !x.ok);
  const reasons = [...new Set(bad.map((x) => (x.error ?? "failed").replace(/\.$/, "")))];
  let t = `Converted ${ok.length}`;
  if (bad.length) t += `, skipped ${bad.length}: ${reasons.slice(0, 2).join("; ")}`;
  if (r.cancelled) t += " (cancelled)";
  const sw = r.switch;
  if (sw) {
    const errs = [sw.own, sw.rekordbox, sw.engine].filter((l) => l?.error).length;
    if (errs) t += ". A library could not be switched: see the Convert tab";
  }
  return t;
}

async function runSelection(ids: number[]) {
  if (busy || !ids.length) return;
  busy = true;
  const stop = () => void convertCancel();
  setBackgroundActivity("Converting…", stop, null);
  const un = await onConvertProgress((p) =>
    setBackgroundActivity(`Converting ${p.done} of ${p.total}${p.current ? `: ${p.current}` : ""}`, stop, progressOf(p.done, p.total)),
  );
  try {
    const r = await convertRun(ids, null, null);
    setBackgroundActivity("");
    flash(summarise(r), 15000);
    window.dispatchEvent(new Event("krate:tracks-changed"));
  } catch (e) {
    setBackgroundActivity("");
    flash(String(e), 60000);
  } finally {
    un();
    busy = false;
  }
}

const convert: FeatureUI = {
  id: "convert",
  tab: { label: "Convert", order: 35, component: ConvertTab },
  setupSteps: [{ id: "convert", title: "Conversion", blurb: "Which format \"Convert to …\" makes.", order: 40, component: SetupConvert }],
  settingsPages: [{ id: "convert", name: "Convert", hint: "Default format, switching libraries", order: 55, component: ConvertSettings }],
  init: () => {
    const load = () => convertSettings().then((s) => (format = s.format)).catch(() => {});
    void load();
    window.addEventListener("krate:convert-settings-changed", (e) => {
      const d = (e as CustomEvent<Cfg>).detail;
      if (d) format = d.format;
      else void load();
    });
    // Songs converted as they're added (setting): show it like a manual run.
    void onAutoConvertProgress((p) => {
      if (p.done >= p.total) return setBackgroundActivity("");
      setBackgroundActivity(
        `Converting new songs ${p.done} of ${p.total}${p.current ? `: ${p.current}` : ""}`,
        () => void convertCancel(),
        progressOf(p.done, p.total),
      );
    });
    addTrackActions({
      label: () => `Convert to ${formatName()}`,
      hint: () => "Convert the selected tracks to the default format (originals are kept; change it in Settings)",
      run: (trackId, trackIds) => void runSelection(trackIds.length ? [...trackIds] : [trackId]),
    });
  },
};
export default convert;

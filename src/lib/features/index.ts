// Every feature with a UI. To remove a feature: delete its folder, its
// line here, and its Rust side (src-tauri/src/features/).
import type { FeatureUI } from "./types";
import analysis from "./analysis/feature";
import backups from "./backups/feature";
import cloud from "./cloud/feature";
import controllers from "./controllers/feature";
import convert from "./convert/feature";
import dvs from "./dvs/feature";
import edit from "./edit/feature";
import library from "./library/feature";
import mytags from "./mytags/feature";
import player from "./player/feature";
import prefs from "./prefs/feature";
import remote from "./remote/feature";
import sync from "./sync/feature";
import tidy from "./tidy/feature";
import versions from "./versions/feature";

export const ALL_FEATURES: FeatureUI[] = [sync, convert, tidy, backups, prefs, player, analysis, versions, edit, remote, mytags, cloud, controllers, dvs, library];

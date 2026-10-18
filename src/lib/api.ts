// Typed wrappers around Tauri IPC commands.
// Components import from here instead of calling `invoke` directly, so every
// command name and its argument/return types live in one place.
import { invoke } from "@tauri-apps/api/core";

export const coreVersion = () => invoke<string>("core_version");

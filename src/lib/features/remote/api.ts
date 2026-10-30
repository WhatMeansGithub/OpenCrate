// IPC wrappers for the remote library feature.
import { invoke } from "@tauri-apps/api/core";

export interface RemoteStatus {
  enabled: boolean;
  running: boolean;
  /** Why it isn't serving though turned on. */
  problem: string | null;
}

export const remoteStatus = () => invoke<RemoteStatus>("remote_status");
export const remoteSetEnabled = (on: boolean) => invoke<RemoteStatus>("remote_set_enabled", { on });
/** The person's answer to a player's request to connect. */
export const remoteAnswer = (id: number, allow: boolean) => invoke<void>("remote_answer", { id, allow });

// Local API settings service: reads the live loopback endpoint settings,
// applies the enable/disable transition (which also starts or stops the
// listener), and rotates the bearer token. Desktop-only: browser previews
// have no local API to configure.

import { invokeTauriRequired } from "#lib/services/runtime.ts";

export interface LocalApiSettingsInfo {
  /** Persisted localApiEnabled flag. */
  enabled: boolean;
  /** Whether the loopback listener is currently bound. */
  running: boolean;
  /** Bound loopback port; stale while `running` is false. */
  port: number;
  /** Current bearer token from `conf/api.token`. */
  token: string;
}

const DESKTOP_ONLY = "Local API settings are only available in the desktop app";

export async function getLocalApiSettings(): Promise<LocalApiSettingsInfo> {
  return invokeTauriRequired<LocalApiSettingsInfo>(
    "get_local_api_settings",
    undefined,
    DESKTOP_ONLY,
  );
}

export async function setLocalApiEnabled(enabled: boolean): Promise<LocalApiSettingsInfo> {
  return invokeTauriRequired<LocalApiSettingsInfo>(
    "set_local_api_enabled",
    { enabled },
    DESKTOP_ONLY,
  );
}

export async function resetLocalApiToken(): Promise<LocalApiSettingsInfo> {
  return invokeTauriRequired<LocalApiSettingsInfo>(
    "reset_local_api_token",
    undefined,
    DESKTOP_ONLY,
  );
}

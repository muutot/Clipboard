import { invokeTauri, invokeTauriRequired } from "#lib/services/runtime.ts";

export interface DiscoveredApplication {
  name: string;
  iconPath: string | null;
}

export interface ApplicationFilterSettings {
  discoveredApplications: string[];
  discoveredApplicationsWithIcons: DiscoveredApplication[];
  ignoredApplications: string[];
}

export async function getApplicationFilterSettings(): Promise<ApplicationFilterSettings | null> {
  return invokeTauri<ApplicationFilterSettings>("get_application_filter_settings");
}

export async function configureIgnoredApplications(applications: string[]): Promise<string[]> {
  return invokeTauriRequired<string[]>(
    "configure_ignored_applications",
    { applications },
    "Application filters are only available in the desktop app",
  );
}

export interface PrivacySettings {
  paused: boolean;
  localOnly: boolean;
  sensitivePatterns: string[];
  /** Minutes after a copy before the system clipboard is cleared; 0 disables. */
  autoClearClipboardMinutes: number;
}

export async function getPrivacySettings(): Promise<PrivacySettings> {
  return invokeTauri<PrivacySettings>("get_privacy_settings", undefined, {
    paused: false,
    localOnly: true,
    sensitivePatterns: [],
    autoClearClipboardMinutes: 0,
  });
}

export async function setPrivacySettings(settings: {
  localOnly?: boolean;
  sensitivePatterns?: string[];
  autoClearClipboardMinutes?: number;
}): Promise<PrivacySettings> {
  return invokeTauriRequired<PrivacySettings>(
    "set_privacy_settings",
    settings,
    "Privacy settings are only available in the desktop app",
  );
}

// Backend markers for network features blocked by local-only mode. Update,
// sync and OCR commands return English sentences; the legacy Chinese OCR
// message is matched too so older backends still localize in the UI.
const LOCAL_ONLY_ERROR_MARKERS = [
  "local-only mode is on",
  "local-only privacy mode",
  "本地模式已开启",
];

/** True when a backend error reports that local-only mode blocked a network action. */
export function isLocalOnlyBlockedError(error: unknown): boolean {
  const text =
    error instanceof Error
      ? error.message
      : typeof error === "string"
        ? error
        : String(error ?? "");
  return LOCAL_ONLY_ERROR_MARKERS.some((marker) => text.includes(marker));
}

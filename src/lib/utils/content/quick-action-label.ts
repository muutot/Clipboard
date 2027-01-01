import { get } from "svelte/store";
import { messages, resolvePath } from "#lib/i18n/index.ts";
import type { LocaleDefinition } from "#lib/i18n/types.ts";
import type { QuickAction, QuickActionLabelKind } from "#lib/services/clipboard.ts";
import { quickActionLabelKind } from "./patterns.ts";

const LABEL_KEYS: Record<QuickActionLabelKind, string> = {
  email: "actions.quickActionEmail",
  phone: "actions.quickActionPhone",
  url: "actions.quickActionUrl",
  date: "actions.quickActionDate",
  color: "actions.quickActionColor",
  amount: "actions.quickActionAmount",
  ip: "actions.quickActionIp",
  otp: "actions.quickActionOtp",
};

const URL_LABEL_MAX_CHARS = 40;

function fallbackDisplayValue(action: QuickAction, kind: QuickActionLabelKind): string {
  if (kind === "email") return action.payload.replace(/^mailto:/i, "");
  if (kind === "phone") return action.payload.replace(/^tel:/i, "");
  return action.payload;
}

function displayValue(action: QuickAction, kind: QuickActionLabelKind): string {
  const raw = action.displayValue ?? fallbackDisplayValue(action, kind);
  if (kind !== "url") return raw;
  const chars = Array.from(raw);
  return chars.length <= URL_LABEL_MAX_CHARS
    ? raw
    : `${chars.slice(0, URL_LABEL_MAX_CHARS).join("")}...`;
}

/** Localized quick-action button label, matching the backend's 40-char URL truncation. */
export function quickActionLabel(
  action: QuickAction,
  source: LocaleDefinition = get(messages),
): string {
  const kind = quickActionLabelKind(action);
  return resolvePath(source, LABEL_KEYS[kind], { value: displayValue(action, kind) });
}

import type { QuickAction, QuickActionLabelKind } from "#lib/services/clipboard.ts";

export const EMAIL_RE = /[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}/g;
export const URL_RE = /https?:\/\/[^\s)\u3000-\u303F\uFF00-\uFFEF]+/g;
export const PHONE_RE = /(?:\+?\d{1,3}[-.\s]?)?\(?\d{2,4}\)?[-.\s]?\d{3,4}[-.\s]?\d{4,}/g;
/** HEX colors: 3/4-digit shorthand plus 6/8-digit #RRGGBB[AA] forms, matching
 * the quickActionKind fallback classifier in this file. Alternation is
 * longest-first so 8-digit values are not truncated to 6 by the boundary. */
export const COLOR_RE = /#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{4}|[0-9a-fA-F]{3})\b/g;

/** ASCII sentence punctuation commonly glued to a copied URL; it ends the
 * sentence, not the address. Full-width/CJK punctuation never appears bare
 * in a valid URL, so URL_RE itself stops there. */
const URL_TRAILING_PUNCT = /[.,;:!?"'»…]+$/;

function normalizeUrl(raw: string): string {
  return raw.replace(URL_TRAILING_PUNCT, "");
}

export function extractEmails(text: string): string[] {
  return [...new Set(text.match(EMAIL_RE) ?? [])];
}

export function extractUrls(text: string): string[] {
  return [...new Set((text.match(URL_RE) ?? []).map(normalizeUrl))];
}

export function extractPhones(text: string): string[] {
  return [...new Set(text.match(PHONE_RE) ?? [])];
}

export function extractColors(text: string): string[] {
  return [...new Set(text.match(COLOR_RE) ?? [])];
}

const OTP_ASCII_KEYWORDS = [
  "2-step verification code",
  "two-step verification code",
  "verification code",
  "verification pin",
  "verify code",
  "login code",
  "sign-in code",
  "sign in code",
  "signin code",
  "security code",
  "confirmation code",
  "authentication code",
  "auth code",
  "one-time code",
  "one time code",
  "one-time password",
  "one time password",
  "one-time passcode",
  "one time passcode",
  "one-time pin",
  "one time pin",
  "two-factor code",
  "two factor code",
  "2fa code",
  "mfa code",
  "totp",
  "otp",
  "2fa",
  "mfa",
  "your code",
  "the code is",
];

const OTP_CJK_KEYWORDS = [
  "一次性密码",
  "一次性密碼",
  "动态口令",
  "動態口令",
  "动态密码",
  "動態密碼",
  "验证码",
  "驗證碼",
  "校验码",
  "校驗碼",
  "动态码",
  "動態碼",
  "安全码",
  "安全碼",
  "确认码",
  "確認碼",
];

function escapeRegExp(literal: string): string {
  return literal.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

// Same phrase-level keyword rule as the Rust detector: a bare "code" is never
// matched, so zip/promo/error codes do not turn nearby numbers into OTPs.
const OTP_KEYWORD_RE = (() => {
  const ascii = [...OTP_ASCII_KEYWORDS]
    .sort((a, b) => b.length - a.length)
    .map((keyword) => `\\b${escapeRegExp(keyword)}\\b`);
  const cjk = [...OTP_CJK_KEYWORDS]
    .sort((a, b) => b.length - a.length)
    .map((keyword) => escapeRegExp(keyword));
  return new RegExp(`(?:${[...ascii, ...cjk].join("|")})`, "gi");
})();

const OTP_AFTER_RE =
  /^\s*(?:[（(][^）)]{0,24}[）)]\s*)?(?:(?:is|are)\b\s*[:：]?\s*|(?:为|為|是)\s*[:：]?\s*)?[:：=\-—]?\s*([A-Za-z0-9]+(?:-[A-Za-z0-9]+)*)/i;
const OTP_BEFORE_RE =
  /([A-Za-z0-9]+(?:-[A-Za-z0-9]+)*)\s*(?:(?:is|are|as)\b\s*[:：]?\s*|(?:为|為|是)\s*[:：]?\s*)((?:[A-Za-z]+\s*|您的|你的|您|你){0,4})$/i;

const REJECTED_OTP_ASCII_WORDS = new Set([
  "not",
  "no",
  "never",
  "invalid",
  "wrong",
  "incorrect",
  "expired",
  "old",
  "previous",
  "prior",
  "last",
  "former",
]);

const REJECTED_OTP_CJK_TERMS = [
  "旧",
  "舊",
  "过期",
  "過期",
  "失效",
  "错误",
  "錯誤",
  "不是",
  "之前",
  "以前",
  "原来",
  "原來",
  "上一个",
  "上一個",
];

function asciiWords(text: string): string[] {
  return text
    .split(/[^A-Za-z0-9]+/)
    .filter(Boolean)
    .map((word) => word.toLowerCase());
}

function forwardOtpContextIsRejected(prefix: string): boolean {
  const tail = prefix.slice(-32);
  const words = asciiWords(tail).slice(-2);
  if (words.some((word) => REJECTED_OTP_ASCII_WORDS.has(word))) return true;
  const cjkTail = prefix.slice(-6);
  return REJECTED_OTP_CJK_TERMS.some((term) => cjkTail.includes(term));
}

function reverseOtpContextIsRejected(middle: string): boolean {
  const words = asciiWords(middle);
  if (words.length > 3) return true;
  return words.some((word) => REJECTED_OTP_ASCII_WORDS.has(word));
}

function isVerificationCode(token: string): boolean {
  if (!/^[A-Za-z0-9]+(?:-[A-Za-z0-9]+)*$/.test(token)) return false;
  const compactLength = token.replace(/-/g, "").length;
  if (compactLength < 4 || compactLength > 8) return false;
  if (!/[0-9]/.test(token)) return false;
  if (!/[A-Za-z]/.test(token)) return /^[0-9]+$/.test(token);
  return true;
}

export function extractVerificationCodes(text: string): string[] {
  const results: string[] = [];
  const push = (token: string | undefined) => {
    if (token && isVerificationCode(token) && !results.includes(token)) results.push(token);
  };

  for (const match of text.matchAll(OTP_KEYWORD_RE)) {
    const keyword = match[0];
    const index = match.index ?? 0;
    const keywordIsAscii = /^[A-Za-z0-9]/.test(keyword);
    const prefix = text.slice(0, index);

    if (!forwardOtpContextIsRejected(prefix)) {
      const suffix = text.slice(index + keyword.length, index + keyword.length + 64);
      const after = OTP_AFTER_RE.exec(suffix);
      const token = after?.[1];
      if (after && token) {
        const tokenOffset = after[0].length - token.length;
        if (!(keywordIsAscii && tokenOffset === 0)) push(token);
      }
    }

    const before = OTP_BEFORE_RE.exec(prefix.slice(-64));
    if (before && !reverseOtpContextIsRejected(before[2] ?? "")) push(before[1]);
  }
  return results;
}

export function parseIsoDate(value: string): Date | null {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(value);
  if (!match) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  if (year < 1 || month < 1 || month > 12 || day < 1) return null;
  const date = new Date(0);
  date.setUTCHours(12, 0, 0, 0);
  date.setUTCFullYear(year, month - 1, day);
  if (
    date.getUTCFullYear() !== year ||
    date.getUTCMonth() !== month - 1 ||
    date.getUTCDate() !== day
  ) {
    return null;
  }
  return date;
}

function normalizeInlineDate(year: number, month: number, day: number): string | null {
  const isoDate = `${String(year).padStart(4, "0")}-${String(month).padStart(2, "0")}-${String(day).padStart(2, "0")}`;
  return parseIsoDate(isoDate) ? isoDate : null;
}

export function extractDates(text: string): string[] {
  const values: string[] = [];
  const add = (value: string | null) => {
    if (value && !values.includes(value)) values.push(value);
  };

  for (const match of text.matchAll(/\b(\d{4})[-/](\d{1,2})[-/](\d{1,2})\b/g)) {
    add(normalizeInlineDate(Number(match[1]), Number(match[2]), Number(match[3])));
  }
  for (const match of text.matchAll(/\b(\d{4})年(\d{1,2})月(\d{1,2})日/g)) {
    add(normalizeInlineDate(Number(match[1]), Number(match[2]), Number(match[3])));
  }
  for (const match of text.matchAll(/\b(\d{1,2})[-/](\d{1,2})[-/](\d{4})\b/g)) {
    const first = Number(match[1]);
    const second = Number(match[2]);
    const year = Number(match[3]);
    const dayFirst = normalizeInlineDate(year, second, first);
    const monthFirst = normalizeInlineDate(year, first, second);
    if (dayFirst && monthFirst && dayFirst !== monthFirst) continue;
    add(dayFirst ?? monthFirst);
  }

  return values;
}

function findFirstDate(text: string): string | undefined {
  // Every format scans all of its matches and skips candidates that fail
  // calendar validation: returning early on an invalid first candidate
  // (e.g. 9999-99-99) would miss a valid date later in the text.
  for (const m of text.matchAll(/\b(\d{4})[-/](\d{1,2})[-/](\d{1,2})\b/g)) {
    const d = normalizeInlineDate(Number(m[1]), Number(m[2]), Number(m[3]));
    if (d) return d;
  }
  for (const m of text.matchAll(/\b(\d{4})年(\d{1,2})月(\d{1,2})日/g)) {
    const d = normalizeInlineDate(Number(m[1]), Number(m[2]), Number(m[3]));
    if (d) return d;
  }
  const re = /\b(\d{1,2})[-/](\d{1,2})[-/](\d{4})\b/g;
  re.lastIndex = 0;
  for (const m of text.matchAll(re)) {
    const first = Number(m[1]);
    const second = Number(m[2]);
    const year = Number(m[3]);
    const dayFirst = normalizeInlineDate(year, second, first);
    const monthFirst = normalizeInlineDate(year, first, second);
    if (dayFirst && monthFirst && dayFirst !== monthFirst) continue;
    const hit = dayFirst ?? monthFirst;
    // An invalid candidate (neither reading parses) must be skipped, not
    // returned as `undefined`: early-returning here would abandon the
    // remaining matches even though a later one is a valid date.
    if (hit) return hit;
  }
}

export function detectQuickActions(text: string, firstOnly?: boolean): QuickAction[] {
  if (firstOnly) {
    const actions: QuickAction[] = [];

    const email = text.match(/[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}/);
    if (email)
      actions.push({
        label: `Send email to ${email[0]}`,
        actionType: "open",
        payload: `mailto:${email[0]}`,
        kind: "email",
        labelKind: "email",
        displayValue: email[0],
      });

    const phone = text.match(/(?:\+?\d{1,3}[-.\s]?)?\(?\d{2,4}\)?[-.\s]?\d{3,4}[-.\s]?\d{4,}/);
    if (phone)
      actions.push({
        label: `Call ${phone[0]}`,
        actionType: "open",
        payload: `tel:${phone[0].replace(/[^+\d]/g, "")}`,
        kind: "phone",
        labelKind: "phone",
        displayValue: phone[0],
      });

    const url = text.match(URL_RE)?.[0];
    if (url) {
      const normalized = normalizeUrl(url);
      actions.push({
        label: `Open ${normalized}`,
        actionType: "open",
        payload: normalized,
        kind: "url",
        labelKind: "url",
        displayValue: normalized,
      });
    }

    const color = text.match(COLOR_RE)?.[0];
    if (color)
      actions.push({
        label: `Copy color ${color}`,
        actionType: "copy",
        payload: color,
        kind: "color",
        labelKind: "color",
        displayValue: color,
      });

    const date = findFirstDate(text);
    if (date)
      actions.push({
        label: `View date ${date}`,
        actionType: "viewDate",
        payload: date,
        kind: "date",
        labelKind: "date",
        displayValue: date,
      });

    const verificationCode = extractVerificationCodes(text)[0];
    if (verificationCode)
      actions.push({
        label: `Copy verification code ${verificationCode}`,
        actionType: "copy",
        payload: verificationCode,
        kind: "otp",
        labelKind: "otp",
        displayValue: verificationCode,
      });

    return actions;
  }

  const dedupe = (items: QuickAction[]) => {
    const seen = new Set<string>();
    return items.filter((a) => {
      const key = `${a.actionType}:${a.payload}`;
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    });
  };

  return dedupe([
    ...extractEmails(text).map((v) => ({
      label: `Send email to ${v}`,
      actionType: "open" as const,
      payload: `mailto:${v}`,
      kind: "email" as const,
      labelKind: "email" as const,
      displayValue: v,
    })),
    ...extractPhones(text).map((v) => ({
      label: `Call ${v}`,
      actionType: "open" as const,
      payload: `tel:${v.replace(/[^+\d]/g, "")}`,
      kind: "phone" as const,
      labelKind: "phone" as const,
      displayValue: v,
    })),
    ...extractUrls(text).map((v) => ({
      label: `Open ${v}`,
      actionType: "open" as const,
      payload: v,
      kind: "url" as const,
      labelKind: "url" as const,
      displayValue: v,
    })),
    ...extractDates(text).map((v) => ({
      label: `View date ${v}`,
      actionType: "viewDate" as const,
      payload: v,
      kind: "date" as const,
      labelKind: "date" as const,
      displayValue: v,
    })),
    ...extractVerificationCodes(text).map((v) => ({
      label: `Copy verification code ${v}`,
      actionType: "copy" as const,
      payload: v,
      kind: "otp" as const,
      labelKind: "otp" as const,
      displayValue: v,
    })),
    ...extractColors(text).map((v) => ({
      label: `Copy color ${v}`,
      actionType: "copy" as const,
      payload: v,
      kind: "color" as const,
      labelKind: "color" as const,
      displayValue: v,
    })),
  ]);
}

const QUICK_ACTION_HEX_COLOR_RE =
  /^#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/;
const QUICK_ACTION_CSS_COLOR_RE = /^(?:rgba?|hsla?)\(/i;
const QUICK_ACTION_IPV4_RE = /^(?:\d{1,3}\.){3}\d{1,3}$/;
const QUICK_ACTION_IPV6_RE = /^(?:[0-9a-fA-F]{1,4}:){7}[0-9a-fA-F]{1,4}$/;

/**
 * Classifies the translated label bucket for an action. Current backend
 * actions carry `labelKind`; older/fallback actions are split by payload the
 * same way the detector emits them: colors (HEX/RGB/HSL), IP addresses, else
 * amounts.
 */
export function quickActionLabelKind(action: QuickAction): QuickActionLabelKind {
  if (action.labelKind) return action.labelKind;
  if (action.kind && action.kind !== "copy") return action.kind;
  if (action.actionType === "viewDate") return "date";
  if (action.payload.startsWith("mailto:")) return "email";
  if (action.payload.startsWith("tel:")) return "phone";
  if (action.actionType === "open") return "url";
  if (
    QUICK_ACTION_HEX_COLOR_RE.test(action.payload) ||
    QUICK_ACTION_CSS_COLOR_RE.test(action.payload)
  ) {
    return "color";
  }
  if (QUICK_ACTION_IPV4_RE.test(action.payload) || QUICK_ACTION_IPV6_RE.test(action.payload)) {
    return "ip";
  }
  return "amount";
}

/**
 * Resolves the icon/category bucket for a detected content action, preferring
 * the backend-provided `kind` and falling back to payload/action inspection.
 */
export function quickActionKind(
  action: QuickAction,
): "url" | "email" | "phone" | "date" | "color" | "otp" | "copy" {
  if (action.labelKind === "otp") return "otp";
  if (action.kind) return action.kind;
  if (action.actionType === "viewDate") return "date";
  if (action.payload.startsWith("mailto:")) return "email";
  if (action.payload.startsWith("tel:")) return "phone";
  if (
    action.actionType === "open" &&
    (action.payload.startsWith("http://") || action.payload.startsWith("https://"))
  )
    return "url";
  if (
    action.actionType === "copy" &&
    /^(?:#[0-9a-fA-F]{3}|#[0-9a-fA-F]{4}|#[0-9a-fA-F]{6}|#[0-9a-fA-F]{8})$/.test(action.payload)
  )
    return "color";
  return "copy";
}

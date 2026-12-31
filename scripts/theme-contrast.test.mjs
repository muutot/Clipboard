import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import {
  DARK_THEME_COLORS,
  DEFAULT_ICON_COLORS,
  LIGHT_ICON_COLOR_OVERRIDES,
  LIGHT_THEME_COLORS,
  defaultIconColor,
} from "../src/lib/types/clipboard.ts";
import { THEME_COLOR_CSS_VARS } from "../src/lib/utils/settings/theme.ts";
import { TAG_COLOR_PRESETS } from "../src/lib/data/tag-colors.ts";

/**
 * Preset palette contrast contract (WCAG 2.1 relative luminance). These are the
 * pairs the UI actually paints; custom user themes are not constrained, but the
 * shipped presets must stay AA for text (4.5:1) and for white labels on solid
 * fills. The dark solid fills and semantic text inks mirror the `color-mix`
 * factors in `app.css` (80% selection / 82% danger solids, 75% white text ink)
 * and the `-hover` factor (86% of the solid).
 */
const DARK_SELECTION_SOLID_MIX = 0.8;
const DARK_DANGER_SOLID_MIX = 0.82;
const SOLID_HOVER_MIX = 0.86;
const DARK_SEMANTIC_TEXT_MIX = 0.75;
/** TagChip.svelte: 35% accent + 65% `--text-primary` ink on a 12% accent wash. */
const TAG_CHIP_INK_MIX = 0.35;
const TAG_CHIP_WASH_MIX = 0.12;
/** ClipboardCard.svelte `.card-order`: 22% selection tint over `--card-bg`. */
const CARD_ORDER_SELECTION_MIX = 0.22;
/** Built-in icons that share the amber (favorite/warning-family) palette entry. */
const AMBER_ICON_NAMES = ["star", "filter", "edit", "pause"];

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const appCss = readFileSync(join(root, "src", "app.css"), "utf8");
const themeInit = readFileSync(join(root, "static", "theme-init.js"), "utf8");

function toRgb(hex) {
  const h = hex.replace("#", "");
  return [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16));
}

function channel(value) {
  const c = value / 255;
  return c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
}

function luminance(hex) {
  const [r, g, b] = toRgb(hex).map(channel);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(foreground, background) {
  const a = luminance(foreground);
  const b = luminance(background);
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}

function mix(a, b, weight) {
  const ca = toRgb(a);
  const cb = toRgb(b);
  return (
    "#" +
    ca
      .map((value, i) =>
        Math.round(value * weight + cb[i] * (1 - weight))
          .toString(16)
          .padStart(2, "0"),
      )
      .join("")
  );
}

function expectAtLeast(pairs, minimum) {
  const failures = pairs
    .map(([label, fg, bg]) => ({ label, ratio: contrast(fg, bg) }))
    .filter(({ ratio }) => ratio < minimum);
  expect(failures, `contrast failures: ${JSON.stringify(failures)}`).toEqual([]);
}

function textPairs(colors) {
  const surfaces = [
    ["bg", colors.bg],
    ["card", colors.cardBg],
    ["surface", colors.surfaceBg],
    ["hover", colors.hoverBg],
    ["input", colors.inputBg],
    ["status", colors.statusBarBg],
  ];
  return [
    ...surfaces.map(([name, bg]) => [`primary on ${name}`, colors.textPrimary, bg]),
    ...surfaces.map(([name, bg]) => [`secondary on ${name}`, colors.textSecondary, bg]),
    ...surfaces.map(([name, bg]) => [`muted on ${name}`, colors.textMuted, bg]),
    ...surfaces
      .filter(([name]) => ["bg", "card", "surface", "input"].includes(name))
      .map(([name, bg]) => [`faint on ${name}`, colors.textFaint, bg]),
    ["placeholder on surface", colors.placeholderColor, colors.surfaceBg],
    ["placeholder on input", colors.placeholderColor, colors.inputBg],
  ];
}

describe("preset palette contrast", () => {
  it("keeps light text tokens at AA on every surface they paint", () => {
    expectAtLeast(textPairs(LIGHT_THEME_COLORS), 4.5);
  });

  it("keeps dark text tokens at AA on every surface they paint", () => {
    expectAtLeast(textPairs(DARK_THEME_COLORS), 4.5);
  });

  it("keeps light semantic ink readable on plain and tinted surfaces", () => {
    const pairs = ["successColor", "dangerColor", "warningColor"].flatMap((key) => {
      const ink = LIGHT_THEME_COLORS[key];
      return [
        [`${key} on surface`, ink, LIGHT_THEME_COLORS.surfaceBg],
        [`${key} on bg`, ink, LIGHT_THEME_COLORS.bg],
        [`${key} on input`, ink, LIGHT_THEME_COLORS.inputBg],
        [`${key} on hover`, ink, LIGHT_THEME_COLORS.hoverBg],
        [`${key} on 12% tint`, ink, mix(ink, LIGHT_THEME_COLORS.surfaceBg, 0.12)],
      ];
    });
    expectAtLeast(pairs, 4.5);
  });

  it("keeps dark semantic ink readable on plain and tinted surfaces", () => {
    const pairs = ["successColor", "dangerColor", "warningColor"].flatMap((key) => {
      const base = DARK_THEME_COLORS[key];
      const ink = mix(base, "#ffffff", DARK_SEMANTIC_TEXT_MIX);
      return [
        [`${key} ink on bg`, ink, DARK_THEME_COLORS.bg],
        [`${key} ink on surface`, ink, DARK_THEME_COLORS.surfaceBg],
        [`${key} ink on hover`, ink, DARK_THEME_COLORS.hoverBg],
        [`${key} ink on 12% tint`, ink, mix(base, DARK_THEME_COLORS.surfaceBg, 0.12)],
      ];
    });
    expectAtLeast(pairs, 4.5);
  });

  it("keeps white labels readable on solid fills and their hover shades", () => {
    const lightSelection = LIGHT_THEME_COLORS.selectionColor;
    const lightDanger = LIGHT_THEME_COLORS.dangerColor;
    const darkSelection = mix(
      DARK_THEME_COLORS.selectionColor,
      "#000000",
      DARK_SELECTION_SOLID_MIX,
    );
    const darkDanger = mix(DARK_THEME_COLORS.dangerColor, "#000000", DARK_DANGER_SOLID_MIX);
    expectAtLeast(
      [
        ["light selection", "#ffffff", lightSelection],
        ["light selection hover", "#ffffff", mix(lightSelection, "#000000", SOLID_HOVER_MIX)],
        ["light danger", "#ffffff", lightDanger],
        ["light danger hover", "#ffffff", mix(lightDanger, "#000000", SOLID_HOVER_MIX)],
        ["dark selection", "#ffffff", darkSelection],
        ["dark selection hover", "#ffffff", mix(darkSelection, "#000000", SOLID_HOVER_MIX)],
        ["dark danger", "#ffffff", darkDanger],
        ["dark danger hover", "#ffffff", mix(darkDanger, "#000000", SOLID_HOVER_MIX)],
      ],
      4.5,
    );
  });
});

describe("tag chip preset accent readability", () => {
  it.each([
    ["light", LIGHT_THEME_COLORS],
    ["dark", DARK_THEME_COLORS],
  ])("keeps every preset tag label at AA in the %s palette", (_name, colors) => {
    const pairs = TAG_COLOR_PRESETS.map((accent) => {
      const background = mix(accent, colors.surfaceBg, TAG_CHIP_WASH_MIX);
      const ink = mix(accent, colors.textPrimary, TAG_CHIP_INK_MIX);
      return [`${accent} on ${background}`, ink, background];
    });
    expectAtLeast(pairs, 4.5);
  });
});

function iconSurfaces(colors) {
  return [
    ["bg", colors.bg],
    ["card", colors.cardBg],
    ["surface", colors.surfaceBg],
    ["input", colors.inputBg],
    ["hover", colors.hoverBg],
    ["status", colors.statusBarBg],
  ];
}

describe("favorite and amber icon contrast", () => {
  it("keeps the light amber icons at non-text AA on light surfaces", () => {
    const pairs = AMBER_ICON_NAMES.flatMap((name) => {
      const ink = LIGHT_ICON_COLOR_OVERRIDES[name];
      expect(ink, name).toBeTruthy();
      expect(defaultIconColor(name, "light")).toBe(ink);
      return iconSurfaces(LIGHT_THEME_COLORS).map(([surface, bg]) => [
        `light ${name} on ${surface}`,
        ink,
        bg,
      ]);
    });
    expectAtLeast(pairs, 3);
  });

  it("keeps the dark amber icons at non-text AA on dark surfaces", () => {
    const pairs = AMBER_ICON_NAMES.flatMap((name) => {
      const ink = defaultIconColor(name, "dark");
      expect(ink).toBe(DEFAULT_ICON_COLORS[name]);
      return iconSurfaces(DARK_THEME_COLORS).map(([surface, bg]) => [
        `dark ${name} on ${surface}`,
        ink,
        bg,
      ]);
    });
    expectAtLeast(pairs, 3);
  });

  it("keeps the monochrome favorite state readable on the hover surface", () => {
    expectAtLeast(
      [
        ["light favorite on hover", defaultIconColor("star", "light"), LIGHT_THEME_COLORS.hoverBg],
        ["dark favorite on hover", defaultIconColor("star", "dark"), DARK_THEME_COLORS.hoverBg],
      ],
      3,
    );
  });

  it("keeps the card-order numeral at AA on its selection-tinted badge", () => {
    for (const [scheme, colors] of [
      ["light", LIGHT_THEME_COLORS],
      ["dark", DARK_THEME_COLORS],
    ]) {
      const badge = mix(colors.selectionColor, colors.cardBg, CARD_ORDER_SELECTION_MIX);
      expect(
        contrast(colors.textPrimary, badge),
        `${scheme} card-order on ${badge}`,
      ).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("aligns --favorite-color with the built-in amber star in both schemes", () => {
    const lightFavorite = appCss.match(
      /:root\s*\{[^}]*?--favorite-color:\s*(#[0-9a-fA-F]{6})/i,
    )?.[1];
    expect(lightFavorite?.toLowerCase()).toBe(defaultIconColor("star", "light").toLowerCase());
    const darkBlocks = [
      appCss.match(/:root:not\(\[data-theme-scheme="light"\]\)\s*\{([^}]*)\}/)?.[1],
      appCss.match(/:root\[data-theme-scheme="dark"\]\s*\{([^}]*)\}/)?.[1],
    ];
    for (const block of darkBlocks) {
      expect(block).toBeTruthy();
      expect(parseVars(block)["--favorite-color"]).toBe(
        defaultIconColor("star", "dark").toLowerCase(),
      );
    }
  });
});

function parseVars(list) {
  const vars = {};
  for (const match of list.matchAll(/"?(--[a-z0-9-]+)"?\s*:\s*"?(#[0-9a-fA-F]{6})"?\s*[;,]/g)) {
    vars[match[1]] = match[2].toLowerCase();
  }
  return vars;
}

function expectVarsMatch(colors, vars) {
  for (const key of Object.keys(THEME_COLOR_CSS_VARS)) {
    const name = THEME_COLOR_CSS_VARS[key];
    expect(vars[name], `${name}`).toBe(colors[key].toLowerCase());
  }
}

describe("preset palette sources stay aligned", () => {
  it("matches app.css light defaults and dark media fallbacks", () => {
    const [lightBlock, darkBlock] = appCss.split("@media (prefers-color-scheme: dark)");
    expectVarsMatch(LIGHT_THEME_COLORS, parseVars(lightBlock));
    expectVarsMatch(DARK_THEME_COLORS, parseVars(darkBlock.split(":root:not(")[0]));
  });

  it("matches static/theme-init.js first-paint palettes", () => {
    const [lightPart, darkPart] = themeInit.split("var dark = {");
    expectVarsMatch(LIGHT_THEME_COLORS, parseVars(lightPart));
    expectVarsMatch(DARK_THEME_COLORS, parseVars(darkPart.split("var vars")[0]));
  });
});

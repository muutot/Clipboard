import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  formatPauseRemaining,
  formatPauseUntil,
  getPrivacyStatus,
  parsePrivacyPauseState,
  parsePrivacyStatus,
  pausePrivacyFor,
  setSkipNextCapture,
  togglePrivacyPause,
} from "./privacy-pause.ts";

const runtime = vi.hoisted(() => ({
  invokeTauri: vi.fn(),
  invokeTauriRequired: vi.fn(),
}));

vi.mock("#lib/services/runtime.ts", () => ({
  invokeTauri: runtime.invokeTauri,
  invokeTauriRequired: runtime.invokeTauriRequired,
}));

const activePause = { paused: false, pauseUntilMs: null, skipNextCapture: false };
const activeStatus = { ...activePause, masterPasswordHashSet: false };

beforeEach(() => {
  runtime.invokeTauri.mockReset();
  runtime.invokeTauriRequired.mockReset();
});

describe("privacy pause contract", () => {
  it("validates pause event payloads and drops extra fields", () => {
    expect(parsePrivacyPauseState(activePause)).toEqual(activePause);
    expect(
      parsePrivacyPauseState({
        paused: true,
        pauseUntilMs: 1234,
        skipNextCapture: true,
        text: "secret",
      }),
    ).toEqual({ paused: true, pauseUntilMs: 1234, skipNextCapture: true });
    expect(parsePrivacyPauseState(null)).toBeNull();
    expect(parsePrivacyPauseState(true)).toBeNull();
    expect(parsePrivacyPauseState({ paused: true })).toBeNull();
    expect(
      parsePrivacyPauseState({ paused: true, pauseUntilMs: Number.NaN, skipNextCapture: false }),
    ).toBeNull();
    expect(
      parsePrivacyPauseState({ paused: true, pauseUntilMs: null, skipNextCapture: "yes" }),
    ).toBeNull();
  });

  it("parses status responses and defaults a missing master-password flag", () => {
    expect(parsePrivacyStatus({ ...activeStatus, masterPasswordHashSet: true })).toEqual({
      ...activeStatus,
      masterPasswordHashSet: true,
    });
    expect(parsePrivacyStatus(activePause)).toEqual(activeStatus);
    expect(parsePrivacyStatus({ paused: "no" })).toBeNull();
  });

  it("formats remaining time and the local end clock", () => {
    expect(formatPauseRemaining(900_000)).toBe("15:00");
    expect(formatPauseRemaining(61_000)).toBe("1:01");
    expect(formatPauseRemaining(500)).toBe("0:01");
    expect(formatPauseRemaining(-500)).toBe("0:00");
    expect(formatPauseUntil(new Date(2027, 0, 2, 14, 5).getTime())).toBe("14:05");
    expect(formatPauseUntil(new Date(2027, 0, 2, 9, 7).getTime())).toBe("09:07");
  });

  it("invokes pause commands with the backend argument names", async () => {
    runtime.invokeTauri.mockResolvedValue({ ...activeStatus, paused: true });
    await expect(getPrivacyStatus()).resolves.toEqual({ ...activeStatus, paused: true });
    expect(runtime.invokeTauri).toHaveBeenCalledWith("get_privacy_status");

    runtime.invokeTauri.mockResolvedValue(null);
    await expect(getPrivacyStatus()).resolves.toBeNull();

    runtime.invokeTauriRequired.mockResolvedValue({ ...activeStatus, paused: true });
    await expect(togglePrivacyPause()).resolves.toEqual({ ...activeStatus, paused: true });
    expect(runtime.invokeTauriRequired).toHaveBeenCalledWith(
      "toggle_privacy_pause",
      undefined,
      expect.any(String),
    );

    const until = 1_800_000_000_000;
    runtime.invokeTauriRequired.mockResolvedValue({
      ...activeStatus,
      paused: true,
      pauseUntilMs: until,
    });
    await expect(pausePrivacyFor(30)).resolves.toEqual({
      ...activeStatus,
      paused: true,
      pauseUntilMs: until,
    });
    expect(runtime.invokeTauriRequired).toHaveBeenCalledWith(
      "pause_privacy_for",
      { minutes: 30 },
      expect.any(String),
    );

    runtime.invokeTauriRequired.mockResolvedValue({ ...activePause, skipNextCapture: true });
    await expect(setSkipNextCapture(true)).resolves.toEqual({
      ...activePause,
      skipNextCapture: true,
    });
    expect(runtime.invokeTauriRequired).toHaveBeenCalledWith(
      "set_skip_next_capture",
      { enabled: true },
      expect.any(String),
    );
  });

  it("rejects malformed command responses", async () => {
    runtime.invokeTauriRequired.mockResolvedValue({ paused: true });
    await expect(togglePrivacyPause()).rejects.toThrow("Invalid privacy status response");
    await expect(pausePrivacyFor(15)).rejects.toThrow("Invalid privacy status response");
    await expect(setSkipNextCapture(false)).rejects.toThrow("Invalid privacy pause response");
  });
});

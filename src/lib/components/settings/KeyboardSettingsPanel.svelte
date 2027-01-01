<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import { createFeedback } from "#lib/utils/settings/feedback.svelte.ts";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import AppIcon from "#lib/components/card/AppIcon.svelte";
  import type { IconName } from "#lib/types/clipboard.ts";
  import EntryHeading from "#lib/components/settings/settings-entries/EntryHeading.svelte";
  import {
    configureKeyboardShortcuts,
    getHotkeyRegistrationFailures,
    getKeyboardConfig,
    isKeyboardShortcutConflict,
    parseKeyboardRegistrationFailure,
    resetKeyboardConfig,
    type KeyboardConfig,
  } from "#lib/services/keyboard.ts";
  import {
    HOTKEY_REGISTRATION_CLEARED_EVENT,
    HOTKEY_REGISTRATION_FAILED_EVENT,
    hotkeyRegistrationMessage,
    parseHotkeyRegistrationFailure,
    upsertHotkeyRegistrationFailure,
    type HotkeyRegistrationFailure,
  } from "#lib/services/hotkey-notice.ts";
  import { defaultShortcutsFor } from "#lib/keyboard-defaults.ts";
  import { getRuntimeInfo, isTauriRuntime } from "#lib/services/runtime.ts";
  import {
    HOTKEY_ACTIONS,
    type HotkeyActionDef,
    type HotkeyCategory,
  } from "#lib/keyboard-registry.ts";
  import { messages, resolvePath } from "#lib/i18n/index.ts";

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  interface Props {
    onclose: () => void;
    showHeader?: boolean;
    category?: HotkeyCategory;
    resetToken?: number;
    configPath?: string | null;
  }

  let {
    onclose,
    showHeader = true,
    category = "item",
    resetToken = 0,
    configPath = null,
  }: Props = $props();
  let config = $state<KeyboardConfig | null>(null);
  let loading = $state(true);
  const feedback = createFeedback(2000);
  // Registration conflicts need longer on screen than a save confirmation:
  // the message names an action and a reason the user has to read and act on.
  const conflictFeedback = createFeedback(10000);
  // Refused OS registrations stay visible until the backend reports a clean
  // re-registration or the user dismisses the notice, matching the main
  // window strip; a save confirmation never hides them.
  let registrationFailures = $state<HotkeyRegistrationFailure[]>([]);
  let registrationFailuresRevision = 0;
  let unlistenRegistrationFailure: (() => void) | undefined;
  let unlistenRegistrationCleared: (() => void) | undefined;
  let recordingAction = $state("");
  let recordingTimer: ReturnType<typeof setTimeout> | undefined;
  let configRequestId = 0;
  let componentDestroyed = false;
  const registrationNotice = $derived(
    registrationFailures.map((failure) => hotkeyRegistrationMessage(failure, _t)).join(" "),
  );
  const feedbackMessage = $derived(
    [registrationNotice, conflictFeedback.message, feedback.message].filter(Boolean).join(" "),
  );
  const feedbackSuccess = $derived(
    registrationFailures.length === 0 && !conflictFeedback.message && feedback.success,
  );
  // Optimistic defaults: assume native backends work so the notes only appear
  // once the backend has said otherwise. Capabilities are stable for the
  // process lifetime, so there is no flash of a wrong notice the way an
  // async-loaded control value would have.
  let globalShortcutSupported = $state(true);
  let quickPasteSupported = $state(true);

  interface SystemAction {
    id: string;
    labelKey?: string;
    descKey?: string;
    description: string;
    icon: IconName;
    defaults: string[];
    cat: HotkeyCategory;
    system?: boolean;
    searchId?: string | null;
  }

  // Display metadata comes from the single action registry
  // (`#lib/keyboard-registry.ts`): a new shortcut appears here with no panel
  // edits once its registry row (+ `keyboard-defaults.json` default) lands.
  const SYSTEM_ACTIONS: SystemAction[] = HOTKEY_ACTIONS.map((def: HotkeyActionDef) => ({
    id: def.id,
    labelKey: def.labelKey,
    descKey: def.descKey,
    description: "",
    icon: def.icon,
    defaults: defaultShortcutsFor(def.id),
    cat: def.category,
    system: def.system,
    searchId: def.searchId ?? null,
  }));

  const categoryActions = $derived.by(() => {
    return SYSTEM_ACTIONS.filter((a) => a.cat === category);
  });

  function actionLabel(action: SystemAction): string {
    if (action.labelKey) {
      const label = _t(action.labelKey as keyof typeof $messages);
      if (label) return label;
    }
    const m = action.id.match(/^quickCopy(\d+)$/);
    if (m) return _t("keyboard.quickCopyDesc", { n: Number(m[1]) });
    return action.id;
  }

  function settingsSearchIdForAction(action: SystemAction): string | null {
    return action.searchId ?? null;
  }

  function actionDesc(action: SystemAction): string {
    if (action.descKey) {
      const m = action.id.match(/^quickCopy(\d+)$/);
      if (m) return _t(action.descKey as keyof typeof $messages, { n: Number(m[1]) });
      return _t(action.descKey as keyof typeof $messages);
    }
    return action.description;
  }

  function bindingErrorMessage(error: unknown): string {
    if (isKeyboardShortcutConflict(error)) {
      const labelFor = (id: string) => {
        const action = SYSTEM_ACTIONS.find((entry) => entry.id === id);
        return action ? actionLabel(action) : id;
      };
      return _t("keyboard.shortcutConflict", {
        shortcut: error.shortcut,
        firstAction: labelFor(error.firstAction),
        secondAction: labelFor(error.secondAction),
      });
    }
    return _t("keyboard.saveFailed");
  }

  function bindingsFor(action: string): string[] {
    if (!config) return [];
    return config.shortcuts[action] ?? [];
  }

  const ARROW_GLYPHS: Record<string, string> = {
    Arrowup: "↑",
    Arrowdown: "↓",
    Arrowright: "→",
    Arrowleft: "←",
  };

  function arrowGlyph(shortcut: string): string | null {
    return ARROW_GLYPHS[shortcut] ?? null;
  }

  function shortcutLabel(shortcut: string): string {
    return arrowGlyph(shortcut) ?? shortcut;
  }

  onMount(() => {
    void loadConfig();
    void loadPlatformSupport();
    // The backend rolls back or falls back when the OS refuses a chord and
    // reports the outcome here; keep showing it until it reports a clean
    // registration or the user dismisses the main-window notice.
    listen<unknown>(HOTKEY_REGISTRATION_FAILED_EVENT, (event) => {
      const failure = parseHotkeyRegistrationFailure(event.payload);
      if (!failure) return;
      registrationFailuresRevision += 1;
      registrationFailures = upsertHotkeyRegistrationFailure(registrationFailures, failure);
      conflictFeedback.clear();
    }).then((unlisten) => {
      if (componentDestroyed) unlisten();
      else unlistenRegistrationFailure = unlisten;
    });
    listen(HOTKEY_REGISTRATION_CLEARED_EVENT, () => {
      registrationFailuresRevision += 1;
      registrationFailures = [];
    }).then((unlisten) => {
      if (componentDestroyed) unlisten();
      else unlistenRegistrationCleared = unlisten;
    });
    // Startup registration failures are emitted before this panel mounts; the
    // backend keeps the unresolved set so this read still shows them. A
    // failure or cleared event received while this read is in flight is newer.
    const revision = registrationFailuresRevision;
    void getHotkeyRegistrationFailures()
      .then((failures) => {
        if (componentDestroyed || revision !== registrationFailuresRevision) return;
        if (failures.length > 0) registrationFailures = failures;
      })
      .catch((error) => console.warn("Unable to load hotkey registration failures", error));
  });

  $effect(() => {
    resetToken;
    if (resetToken > 0) void loadConfig();
  });

  /**
   * Whether the running OS actually registers a global shortcut and has a
   * working quick-paste backend.
   *
   * Without these checks the Global tab invites the user to bind Alt+C on
   * macOS or Linux when the non-Windows hotkey stub never fires, and Paste on
   * an unsupported Wayland desktop silently falls back to copying. The
   * settings are stored and reported as saved either way.
   */
  async function loadPlatformSupport() {
    if (!isTauriRuntime()) return;
    const runtime = await getRuntimeInfo();
    if (componentDestroyed || !runtime) return;
    globalShortcutSupported = runtime.capabilities.globalShortcut;
    quickPasteSupported = runtime.capabilities.quickPaste;
  }

  async function loadConfig() {
    const requestId = ++configRequestId;
    loading = true;
    feedback.clear();

    try {
      const loadedConfig = await getKeyboardConfig();
      if (componentDestroyed || requestId !== configRequestId) return;
      config = loadedConfig;
      if (!loadedConfig) feedback.show(_t("keyboard.browserUnavailable"), false);
    } catch (error) {
      if (!componentDestroyed && requestId === configRequestId) {
        feedback.show(error instanceof Error ? error.message : String(error), false);
      }
    } finally {
      if (!componentDestroyed && requestId === configRequestId) loading = false;
    }
  }

  /** Replaces optimistic bindings with the backend's rolled-back/fallback
   * config and shows the persistent failure notice. Returns whether `error`
   * was a structured registration failure. */
  function applyRegistrationFailure(error: unknown): boolean {
    const registrationError = parseKeyboardRegistrationFailure(error);
    if (!registrationError) return false;
    config = registrationError.config;
    registrationFailuresRevision += 1;
    registrationFailures = registrationError.failures;
    conflictFeedback.clear();
    return true;
  }

  function handleResetConfig(): Promise<void> {
    return enqueueBindingOperation(async () => {
      try {
        const resetConfig = await resetKeyboardConfig();
        if (componentDestroyed) return;
        config = resetConfig;
        conflictFeedback.clear();
      } catch (error) {
        if (componentDestroyed || applyRegistrationFailure(error)) return;
        feedback.show(error instanceof Error ? error.message : String(error), false);
      }
    });
  }

  // Binding mutations send the full replacement list computed from the local
  // snapshot, so overlapping operations resolve from a stale snapshot: a chip
  // removal landing during an in-flight recording add resurrects the removed
  // binding, and the reverse order silently drops the newly added one.
  // Serialize them; each queued operation reads the config updated by its
  // predecessor.
  let bindingQueue: Promise<void> = Promise.resolve();

  function enqueueBindingOperation(operation: () => Promise<void>): Promise<void> {
    bindingQueue = bindingQueue.then(operation, operation);
    return bindingQueue;
  }

  async function applyBindingChange(action: string, update: (current: string[]) => string[]) {
    if (!config) return;
    try {
      const normalized = await configureKeyboardShortcuts(
        action,
        update(config.shortcuts[action] ?? []),
      );
      if (componentDestroyed || !config) return;
      config = { ...config, shortcuts: { ...config.shortcuts, [action]: normalized } };
      conflictFeedback.clear();
    } catch (error) {
      if (componentDestroyed) return;
      if (applyRegistrationFailure(error)) return;
      console.warn("Unable to save keyboard bindings", error);
      feedback.show(bindingErrorMessage(error), false);
    }
  }

  function addBinding(action: string, shortcut: string): Promise<void> {
    return enqueueBindingOperation(() =>
      applyBindingChange(action, (current) => [...current, shortcut]),
    );
  }

  function removeBinding(action: string, shortcut: string): Promise<void> {
    return enqueueBindingOperation(() =>
      applyBindingChange(action, (current) => current.filter((s) => s !== shortcut)),
    );
  }

  function startRecording(action: string) {
    stopRecording();
    recordingAction = action;
    // Capture phase so Escape (and every recorded key) is consumed before the
    // settings shell's window keydown listener can close the whole window.
    window.addEventListener("keydown", onRecordingKey, true);
    recordingTimer = setTimeout(() => {
      recordingTimer = undefined;
      stopRecording();
    }, 3000);
  }

  function stopRecording() {
    if (recordingTimer !== undefined) {
      clearTimeout(recordingTimer);
      recordingTimer = undefined;
    }
    recordingAction = "";
    window.removeEventListener("keydown", onRecordingKey, true);
  }

  function onRecordingKey(event: KeyboardEvent) {
    event.preventDefault();
    // Stop other window listeners (the settings shell) from also reacting.
    event.stopImmediatePropagation();

    if (event.key === "Escape") {
      stopRecording();
      return;
    }

    const modKeys = ["Control", "Alt", "Shift", "Meta"];
    if (modKeys.includes(event.key)) return;

    const pressed: string[] = [];
    if (event.ctrlKey) pressed.push("Ctrl");
    if (event.altKey) pressed.push("Alt");
    if (event.shiftKey) pressed.push("Shift");
    if (event.metaKey) pressed.push("Meta");

    const ignored = ["AltGraph", "NumLock", "ScrollLock", "PrintScreen"];
    if (!ignored.includes(event.key)) {
      pressed.push(
        event.key === " " ? "Space" : event.key.length === 1 ? event.key.toUpperCase() : event.key,
      );
    }

    if (pressed.length === 0) return;
    const action = recordingAction;
    stopRecording();
    if (action) void addBinding(action, pressed.join("+"));
  }

  onDestroy(() => {
    componentDestroyed = true;
    configRequestId += 1;
    feedback.dispose();
    conflictFeedback.dispose();
    unlistenRegistrationFailure?.();
    unlistenRegistrationCleared?.();
    if (recordingTimer !== undefined) clearTimeout(recordingTimer);
    // Match the capture flag from startRecording: without `true` the removal
    // is a no-op, the listener survives the component, keeps swallowing every
    // keydown, and writes stray bindings into the keyboard config.
    window.removeEventListener("keydown", onRecordingKey, true);
  });
</script>

{#if showHeader}
  <header>
    <div>
      <span class="eyebrow">{_t("keyboard.settings")}</span>
      <h2>{_t("keyboard.title")}</h2>
      <p>{_t("keyboard.description")}</p>
    </div>
    <button class="close-button" type="button" aria-label={_t("actions.close")} onclick={onclose}>
      ×
    </button>
  </header>
{/if}

{#if loading}
  <div class="settings-state">{_t("keyboard.readingConfig")}</div>
{:else if config}
  <div class="settings-scroll">
    {#if category === "system"}
      <section class="setting-card toggle-card" data-settings-search-id="keyboard.config-file">
        <EntryHeading
          icon="keyboard"
          label={_t("keyboard.shortcutConfigTitle")}
          desc={_t("storage.keyboardConfigNote")}
        />
        <div class="config-bar-actions">
          <button
            type="button"
            class="config-bar-btn"
            onclick={() => {
              if (!configPath) return;
              invoke("reveal_in_explorer", { path: configPath }).catch((error) =>
                feedback.show(String(error), false),
              );
            }}
          >
            <AppIcon name="file" size={13} />
            {_t("keyboard.openFile")}
          </button>
          <button type="button" class="config-bar-btn" onclick={() => void handleResetConfig()}>
            <AppIcon name="restore" size={13} />
            {_t("storage.resetAll")}
          </button>
        </div>
      </section>
      {#if !globalShortcutSupported}
        <p class="settings-platform-note">{_t("keyboard.globalShortcutUnsupported")}</p>
      {/if}
    {/if}
    {#if category === "item" && !quickPasteSupported}
      <p class="settings-platform-note">{_t("keyboard.quickPasteUnsupported")}</p>
    {/if}
    {#each categoryActions as action}
      <section
        class="setting-card toggle-card"
        data-settings-search-id={settingsSearchIdForAction(action)}
      >
        <div class="setting-heading">
          <span class="setting-icon"><AppIcon name={action.icon} size={17} /></span>
          <div>
            <strong>
              {actionLabel(action)}
              {#if action.system}
                <span class="system-badge">{_t("keyboard.systemBadge")}</span>
              {/if}
            </strong>
            <p>{actionDesc(action)}</p>
          </div>
        </div>
        <div class="shortcut-bindings">
          {#if bindingsFor(action.id).length > 0}
            {#each bindingsFor(action.id) as shortcut}
              <div class="binding-chip">
                <kbd class:arrow={arrowGlyph(shortcut) !== null}>{shortcutLabel(shortcut)}</kbd>
                <button
                  type="button"
                  class="binding-chip-close"
                  onclick={() => removeBinding(action.id, shortcut)}
                >
                  &minus;
                </button>
              </div>
            {/each}
          {:else if config && !(action.id in config.shortcuts) && action.defaults.length > 0}
            {#each action.defaults as shortcut}
              <div class="binding-chip default">
                <kbd class:arrow={arrowGlyph(shortcut) !== null}>{shortcutLabel(shortcut)}</kbd>
                <button
                  type="button"
                  class="binding-chip-close"
                  onclick={() => removeBinding(action.id, shortcut)}
                >
                  &minus;
                </button>
              </div>
            {/each}
          {:else}
            <span class="binding-disabled">{_t("keyboard.bindingDisabled")}</span>
          {/if}

          {#if recordingAction === action.id}
            <div class="binding-chip recording">
              <kbd>{_t("keyboard.pressKey")}</kbd>
              <button type="button" class="binding-chip-close" onclick={stopRecording}>
                &times;
              </button>
            </div>
          {:else}
            <button type="button" class="binding-add" onclick={() => startRecording(action.id)}>
              +
            </button>
          {/if}
        </div>
      </section>
    {/each}
  </div>
{:else}
  <div class="settings-state">{feedback.message || _t("keyboard.keyboardUnavailable")}</div>
{/if}

{#if feedbackMessage && config}
  <div class:success={feedbackSuccess} class="settings-feedback">{feedbackMessage}</div>
{/if}

<style>
  .config-bar-actions {
    display: flex;
    flex-shrink: 0;
    gap: 6px;
  }

  .config-bar-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    padding: 5px 10px;
    border: 1px solid var(--border-color);
    border-radius: var(--settings-control-radius, 6px);
    color: var(--text-muted);
    background: var(--card-bg);
    font: inherit;
    font-size: var(--settings-control-size, var(--font-size-secondary, 11px));
    line-height: 1;
    cursor: pointer;
    white-space: nowrap;
  }

  .config-bar-btn:hover {
    color: var(--text-secondary);
    background: var(--hover-bg);
  }

  .system-badge {
    display: inline-block;
    padding: 1px 5px;
    border: 1px solid var(--selection-color);
    border-radius: 4px;
    color: var(--selection-color);
    font-size: 9px;
    font-weight: 500;
    vertical-align: middle;
    margin-left: 4px;
  }

  .shortcut-bindings {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .binding-chip {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 30px;
    padding: 0 10px;
    border: 1px solid var(--border-color);
    border-radius: var(--settings-control-radius, 6px);
    background: var(--input-bg);
    box-sizing: border-box;
  }

  .binding-chip kbd {
    font:
      11px "Cascadia Code",
      Consolas,
      monospace;
    color: var(--text-primary);
  }

  .binding-chip kbd.arrow {
    font-size: clamp(
      13px,
      calc(var(--settings-control-size, var(--font-size-secondary, 11px)) + 4px),
      15px
    );
    line-height: 1;
  }

  .binding-chip.recording {
    border-color: var(--selection-color);
    animation: pulse-recording 1s ease-in-out infinite;
  }

  @keyframes pulse-recording {
    0%,
    100% {
      opacity: 1;
    }
    50% {
      opacity: 0.5;
    }
  }

  .binding-add {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 30px;
    height: 30px;
    padding: 0;
    border: 1px dashed var(--border-color);
    border-radius: var(--settings-control-radius, 6px);
    color: var(--text-muted);
    background: transparent;
    font-size: 17px;
    cursor: pointer;
    transition:
      color 100ms ease,
      border-color 100ms ease;
  }

  .binding-add:hover {
    color: var(--text-secondary);
    border-color: var(--text-muted);
  }

  .binding-disabled {
    color: var(--text-faint);
    font-size: var(--settings-description-size, var(--font-size-secondary, 11px));
    font-style: italic;
  }

  .binding-chip-close {
    position: absolute;
    top: -7px;
    right: -7px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 16px;
    height: 16px;
    padding: 0;
    border: 1px solid var(--border-color);
    border-radius: 50%;
    font-size: 10px;
    line-height: 1;
    color: var(--text-muted);
    background: var(--card-bg);
    cursor: pointer;
    opacity: 0;
    transition: opacity 100ms ease;
  }

  .binding-chip:hover .binding-chip-close {
    opacity: 1;
  }

  .binding-chip-close:hover {
    color: var(--danger-text);
    border-color: var(--danger-color);
    background: color-mix(in srgb, var(--danger-color) 12%, transparent);
  }
</style>

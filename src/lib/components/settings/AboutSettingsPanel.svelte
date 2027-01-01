<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import AppIcon from "#lib/components/card/AppIcon.svelte";
  import CustomSelect from "#lib/components/common/CustomSelect.svelte";
  import UpdateDialog from "#lib/components/settings/UpdateDialog.svelte";
  import EntryHeading from "#lib/components/settings/settings-entries/EntryHeading.svelte";
  import { messages, resolvePath } from "#lib/i18n/index.ts";
  import { getPrivacySettings, isLocalOnlyBlockedError } from "#lib/services/capture.ts";
  import { generalSettings } from "#lib/services/settings.ts";
  import { isTauriRuntime } from "#lib/services/runtime.ts";
  import { exportDiagnosticBundle } from "#lib/services/diagnostics.ts";
  import { checkForUpdate, getRelease, type UpdateInfo } from "#lib/services/update.ts";
  import { formatBytes } from "#lib/utils/content/format.ts";
  import { invoke } from "@tauri-apps/api/core";

  const _t = (path: string, params?: Record<string, string | number>) =>
    resolvePath($messages, path, params);

  interface Props {
    appVersion: string;
    appExecutablePath: string;
    onclose: () => void;
    onfeedback: (message: string, success: boolean) => void;
  }

  let { appVersion, appExecutablePath, onclose, onfeedback }: Props = $props();

  let checkingUpdate = $state(false);
  let exportingDiagnostics = $state(false);
  let localOnly = $state(false);
  let disposed = false;

  onDestroy(() => {
    disposed = true;
  });

  onMount(() => {
    if (!isTauriRuntime()) return;
    // Read-only hint only; the update controls stay usable and report the
    // localized local-only message if the user still triggers a check.
    void getPrivacySettings()
      .then((settings) => {
        if (!disposed && settings) localOnly = settings.localOnly;
      })
      .catch((error) => console.warn("Unable to read privacy settings", error));
  });
  let updateResult = $state<UpdateInfo | null>(null);
  let updateError = $state("");
  let releaseError = $state("");
  let dialogResult = $state<UpdateInfo | null>(null);
  let dialogRequest = 0;
  let showUpdateDialog = $state(false);
  let dialogMode: "current" | "available" = $state("available");
  let loadingRelease = $state(false);

  async function handleViewRelease(): Promise<void> {
    if (!isTauriRuntime() || loadingRelease || !appVersion) return;
    const request = ++dialogRequest;
    showUpdateDialog = false;
    dialogResult = null;
    releaseError = "";
    loadingRelease = true;
    try {
      const result = await getRelease(appVersion);
      if (request !== dialogRequest) return;
      dialogResult = result;
      dialogMode = "current";
      showUpdateDialog = true;
    } catch (error) {
      if (request === dialogRequest) {
        releaseError = isLocalOnlyBlockedError(error)
          ? _t("localOnly.releaseBlocked")
          : _t("about.releaseNotesFailed", {
              error: error instanceof Error ? error.message : String(error),
            });
      }
    } finally {
      loadingRelease = false;
    }
  }

  async function handleCheckUpdate(): Promise<void> {
    if (!isTauriRuntime() || checkingUpdate) return;
    const request = ++dialogRequest;
    showUpdateDialog = false;
    dialogResult = null;
    checkingUpdate = true;
    updateResult = null;
    updateError = "";
    try {
      updateResult = await checkForUpdate();
      if (request === dialogRequest && updateResult.updateAvailable) {
        dialogResult = updateResult;
        dialogMode = "available";
        showUpdateDialog = true;
      }
    } catch (error) {
      updateError = isLocalOnlyBlockedError(error)
        ? _t("localOnly.updateBlocked")
        : _t("about.checkFailed", {
            error: error instanceof Error ? error.message : String(error),
          });
    } finally {
      checkingUpdate = false;
    }
  }

  function closeUpdateDialog() {
    dialogRequest += 1;
    showUpdateDialog = false;
    dialogResult = null;
  }

  async function handleExportDiagnostics(): Promise<void> {
    if (disposed || exportingDiagnostics || !isTauriRuntime()) return;
    exportingDiagnostics = true;
    try {
      const { save } = await import("@tauri-apps/plugin-dialog");
      if (disposed) return;
      const path = await save({
        defaultPath: "clipboard-diagnostics.zip",
        filters: [{ name: "ZIP archive", extensions: ["zip"] }],
      });
      if (disposed || !path) return;
      const result = await exportDiagnosticBundle(path);
      if (disposed) return;
      onfeedback(
        _t("about.diagnosticsExported", { path: result.path, size: formatBytes(result.byteCount) }),
        true,
      );
    } catch (error) {
      if (disposed) return;
      onfeedback(
        _t("about.diagnosticsFailed", {
          error: error instanceof Error ? error.message : String(error),
        }),
        false,
      );
    } finally {
      if (!disposed) exportingDiagnostics = false;
    }
  }
</script>

<div class="settings-scroll">
  <section class="setting-card toggle-card" data-settings-search-id="about.info">
    <div class="setting-heading">
      <span class="brand-icon"><AppIcon name="clipboard" size={18} /></span>
      <div>
        <strong>{_t("app.name")}</strong>
        <p>{_t("about.versionLabel", { version: appVersion })}</p>
      </div>
    </div>
    <div class="about-update-controls" data-settings-search-id="about.update">
      <CustomSelect
        value={$generalSettings.updateSource}
        ariaLabel={_t("about.updateSource")}
        options={[
          { value: "gitcode", label: _t("about.updateSourceGitcode") },
          { value: "github", label: _t("about.updateSourceGithub") },
        ]}
        onchange={(v) => generalSettings.updateSetting("updateSource", v as "gitcode" | "github")}
      />
      <button
        type="button"
        class="settings-action-btn"
        disabled={!appVersion || loadingRelease}
        onclick={handleViewRelease}
      >
        {loadingRelease ? _t("about.loadingReleaseNotes") : _t("about.releaseNotes")}
      </button>
      <button
        type="button"
        class="settings-action-btn"
        disabled={checkingUpdate}
        onclick={handleCheckUpdate}
      >
        {checkingUpdate ? _t("about.checking") : _t("about.checkUpdate")}
      </button>
    </div>
  </section>

  <section class="setting-card">
    <EntryHeading
      icon="file"
      label={_t("about.executablePathTitle")}
      desc={appExecutablePath || _t("about.executablePathEmpty")}
      descClass="about-path"
    />
  </section>

  <section class="setting-card toggle-card">
    <EntryHeading icon="code" label={_t("about.repoTitle")} desc={_t("about.repoDesc")} />
    <div class="about-update-controls">
      <button
        type="button"
        class="settings-action-btn"
        onclick={() =>
          invoke("open_external_url", { url: "https://github.com/muutot/Clipboard" }).catch((err) =>
            console.warn("open_external_url failed:", err),
          )}
      >
        GitHub
      </button>
      <button
        type="button"
        class="settings-action-btn"
        onclick={() =>
          invoke("open_external_url", { url: "https://gitcode.com/m2u/Clipboard" }).catch((err) =>
            console.warn("open_external_url failed:", err),
          )}
      >
        GitCode
      </button>
    </div>
  </section>

  <section class="setting-card toggle-card" data-settings-search-id="about.diagnostics">
    <EntryHeading
      icon="download"
      label={_t("about.diagnosticsTitle")}
      desc={_t("about.diagnosticsDesc")}
    />
    <button
      type="button"
      class="settings-action-btn"
      disabled={exportingDiagnostics || !isTauriRuntime()}
      onclick={handleExportDiagnostics}
    >
      {exportingDiagnostics ? _t("about.exportingDiagnostics") : _t("about.exportDiagnostics")}
    </button>
  </section>

  <section class="setting-card toggle-card" data-settings-search-id="about.devtools">
    <EntryHeading icon="code" label={_t("about.devtoolsTitle")} desc={_t("about.devtoolsDesc")} />
    <button
      type="button"
      class="toggle-switch"
      class:active={$generalSettings.devtoolsShortcutEnabled}
      role="switch"
      aria-checked={$generalSettings.devtoolsShortcutEnabled}
      aria-label={_t("about.devtoolsTitle")}
      onclick={() =>
        generalSettings.updateSetting(
          "devtoolsShortcutEnabled",
          !$generalSettings.devtoolsShortcutEnabled,
        )}
    >
      <span class="toggle-knob"></span>
    </button>
  </section>

  {#if updateResult}
    {#if !updateResult.updateAvailable}
      <div class="about-update-state" role="status">
        <AppIcon name="check" size={14} />
        <span>{_t("about.upToDate")}</span>
      </div>
    {/if}
  {/if}
  {#if localOnly}
    <div class="about-update-state about-update-state--note" role="status">
      <AppIcon name="lock" size={14} />
      <span>{_t("localOnly.updateBlocked")}</span>
    </div>
  {/if}
  {#if updateError}
    <div class="about-update-state about-update-state--fail" role="alert">
      <AppIcon name="x" size={14} />
      <span>{updateError}</span>
    </div>
  {/if}
  {#if releaseError}
    <div class="about-update-state about-update-state--fail" role="alert">
      <AppIcon name="x" size={14} />
      <span>{releaseError}</span>
    </div>
  {/if}
  {#if showUpdateDialog && dialogResult}
    <UpdateDialog result={dialogResult} mode={dialogMode} onclose={closeUpdateDialog} />
  {/if}
</div>

<style>
  .brand-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: 0 0 auto;
    border: 1px solid var(--border-color);
    color: var(--text-secondary);
    background: transparent;
    width: 32px;
    height: 32px;
    border-radius: 9px;
  }

  .about-update-controls {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 0 0 auto;
  }

  .about-update-controls :global(.settings-select) {
    height: 28px;
  }

  /* The <p> renders inside EntryHeading, so the panel class needs :global(). */
  .setting-card :global(.about-path) {
    overflow-wrap: anywhere;
    word-break: break-all;
  }

  .about-update-state {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 8px;
    padding: 7px 10px;
    border: 1px solid color-mix(in srgb, var(--success-color) 35%, transparent);
    border-radius: var(--settings-control-radius);
    color: var(--success-text);
    background: color-mix(in srgb, var(--success-color) 12%, var(--surface-bg));
    font-size: var(--settings-description-size);
  }

  .about-update-state--fail {
    border-color: color-mix(in srgb, var(--danger-color) 35%, transparent);
    color: var(--danger-text);
    background: color-mix(in srgb, var(--danger-color) 12%, var(--surface-bg));
  }

  .about-update-state--note {
    border-color: var(--border-color);
    color: var(--text-secondary);
    background: var(--input-bg);
  }
</style>

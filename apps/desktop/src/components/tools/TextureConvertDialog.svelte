<script lang="ts">
  import { onDestroy, onMount } from "svelte";

  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type {
    TextureConvertBackend,
    TextureConvertFormat,
    TextureMaxEdge,
    TextureOverwritePolicy,
  } from "$lib/types";
  import Modal from "$lib/ui/Modal.svelte";

  interface Props {
    ids: string[];
    onclose: () => void;
  }

  let { ids, onclose }: Props = $props();

  let alive = true;
  let backend = $state<TextureConvertBackend>("todds");
  let format = $state<TextureConvertFormat>("auto");
  let mipmaps = $state(true);
  let fixSize = $state(true);
  let overwrite = $state<TextureOverwritePolicy>("skip");
  let maxEdge = $state<TextureMaxEdge | null>(null);
  let toddsAvailable = $state<boolean | null>(null);
  let checking = $state(true);
  let submitting = $state(false);
  let submitError = $state<string | null>(null);

  const uniqueIds = $derived([...new Set(ids)]);
  const backendAvailable = $derived(
    backend === "rust" || toddsAvailable === true,
  );
  const canSubmit = $derived(
    uniqueIds.length > 0 && !checking && backendAvailable && !submitting,
  );
  const submitTitle = $derived(
    checking
      ? t("mods.texture_convert.loading_status")
      : backend === "todds" && toddsAvailable === false
        ? t("mods.texture_convert.todds_unavailable")
        : t("mods.texture_convert.submit"),
  );

  onMount(async () => {
    try {
      const status = await getApi().getToddsStatus();
      if (alive) {
        toddsAvailable = status.available;
        if (!status.available) backend = "rust";
      }
    } catch {
      if (alive) {
        toddsAvailable = false;
        backend = "rust";
      }
    } finally {
      if (alive) checking = false;
    }
  });

  onDestroy(() => {
    alive = false;
  });

  async function submit(): Promise<void> {
    if (!canSubmit) return;
    submitting = true;
    submitError = null;
    try {
      await getApi().runTextureConvert({
        ids: uniqueIds,
        options: {
          backend,
          format,
          mipmaps,
          fix_size: fixSize,
          overwrite,
          max_edge: backend === "rust" ? maxEdge : null,
        },
      });
      if (!alive) return;
      toasts.push(t("mods.texture_convert.submitted"), "success");
      onclose();
    } catch (cause) {
      if (alive) submitError = errorMessage(cause);
    } finally {
      if (alive) submitting = false;
    }
  }
</script>

{#snippet footer()}
  <button class="btn ghost" type="button" disabled={submitting} onclick={onclose}>
    {t("action.cancel")}
  </button>
  <button
    class="btn primary"
    type="button"
    title={submitTitle}
    disabled={!canSubmit}
    onclick={() => void submit()}
  >
    {submitting
      ? t("mods.texture_convert.submitting")
      : t("mods.texture_convert.submit")}
  </button>
{/snippet}

<Modal
  title={t("mods.texture_convert.title")}
  description={t("mods.texture_convert.description")}
  onclose={onclose}
  width="520px"
  footer={footer}
>
  <div class="convert-stack">
    <p class="selected">
      {t("mods.texture_convert.selected", { count: uniqueIds.length })}
    </p>

    {#if checking}
      <p class="hint">{t("mods.texture_convert.loading_status")}</p>
    {:else if backend === "todds" && toddsAvailable === false}
      <p class="notice error" role="alert">
        {t("mods.texture_convert.todds_unavailable")}
      </p>
    {/if}

    <label class="field" for="texture-convert-backend">
      <span class="field-label">{t("mods.texture_convert.backend")}</span>
      <select
        id="texture-convert-backend"
        value={backend}
        disabled={submitting}
        onchange={(event) => {
          backend = (event.currentTarget as HTMLSelectElement)
            .value as TextureConvertBackend;
          if (backend === "todds") maxEdge = null;
        }}
      >
        <option value="todds">{t("mods.texture_convert.backend.todds")}</option>
        <option value="rust">{t("mods.texture_convert.backend.rust")}</option>
      </select>
    </label>

    <label class="field" for="texture-convert-format">
      <span class="field-label">{t("mods.texture_convert.format")}</span>
      <select
        id="texture-convert-format"
        value={format}
        disabled={submitting}
        onchange={(event) => {
          format = (event.currentTarget as HTMLSelectElement).value as TextureConvertFormat;
        }}
      >
        <option value="auto">{t("mods.texture_convert.format.auto")}</option>
        <option value="bc1">{t("mods.texture_convert.format.bc1")}</option>
        <option value="bc7">{t("mods.texture_convert.format.bc7")}</option>
      </select>
    </label>

    <label class="field" for="texture-convert-max-edge">
      <span class="field-label">{t("mods.texture_convert.max_edge")}</span>
      <select
        id="texture-convert-max-edge"
        value={maxEdge === null ? "none" : String(maxEdge)}
        disabled={submitting || backend === "todds"}
        onchange={(event) => {
          const value = (event.currentTarget as HTMLSelectElement).value;
          maxEdge = value === "none" ? null : (Number(value) as TextureMaxEdge);
        }}
      >
        <option value="none">{t("mods.texture_convert.max_edge.none")}</option>
        <option value="2048">{t("mods.texture_convert.max_edge.2048")}</option>
        <option value="1024">{t("mods.texture_convert.max_edge.1024")}</option>
        <option value="512">{t("mods.texture_convert.max_edge.512")}</option>
      </select>
      {#if backend === "todds"}
        <span class="hint">{t("mods.texture_convert.max_edge.todds_hint")}</span>
      {/if}
    </label>

    <label class="field" for="texture-convert-overwrite">
      <span class="field-label">{t("mods.texture_convert.overwrite")}</span>
      <select
        id="texture-convert-overwrite"
        value={overwrite}
        disabled={submitting}
        onchange={(event) => {
          overwrite = (event.currentTarget as HTMLSelectElement)
            .value as TextureOverwritePolicy;
        }}
      >
        <option value="skip">{t("mods.texture_convert.overwrite.skip")}</option>
        <option value="overwrite">
          {t("mods.texture_convert.overwrite.overwrite")}
        </option>
        <option value="rename">{t("mods.texture_convert.overwrite.rename")}</option>
      </select>
    </label>

    <label class="check">
      <input type="checkbox" bind:checked={mipmaps} disabled={submitting} />
      <span>{t("mods.texture_convert.mipmaps")}</span>
    </label>
    <label class="check">
      <input type="checkbox" bind:checked={fixSize} disabled={submitting} />
      <span>{t("mods.texture_convert.fix_size")}</span>
    </label>

    <p class="hint">{t("mods.texture_convert.note")}</p>
    {#if submitError}
      <p class="notice error" role="alert">{submitError}</p>
    {/if}
  </div>
</Modal>

<style>
  .convert-stack {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .selected {
    margin: 0;
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text);
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .field-label {
    font-size: 12px;
    color: var(--text-muted);
  }

  .field select {
    width: 100%;
    padding: 7px 9px;
    border: 1px solid var(--border);
    border-radius: 7px;
    background: var(--surface);
    color: var(--text);
    font-size: 12.5px;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 12.5px;
    color: var(--text);
    cursor: pointer;
  }

  .hint {
    margin: 0;
    font-size: 11.5px;
    line-height: 1.55;
    color: var(--text-muted);
  }

  .notice {
    margin: 0;
    padding: 8px 10px;
    border-radius: 7px;
    font-size: 12px;
    line-height: 1.5;
  }

  .notice.error {
    border: 1px solid color-mix(in srgb, var(--danger) 40%, transparent);
    background: color-mix(in srgb, var(--danger) 12%, transparent);
    color: var(--danger);
  }
</style>
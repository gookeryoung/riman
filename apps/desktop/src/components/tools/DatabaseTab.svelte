<script lang="ts">
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { formatUnix } from "$lib/format";
  import { i18n, t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type { DbKey, DbStatus } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  let updating = $state<DbKey[]>([]);
  const dbs = $derived(app.bootstrap?.dbs ?? []);
  const readOnly = $derived(app.bootstrap?.read_only ?? false);
  const locale = $derived(i18n.locale === "zh" ? "zh-CN" : "en-US");
  const UPDATABLE: DbKey[] = [
    "steam",
    "community_rules",
    "no_version_warning",
    "use_this_instead",
    "rimworld_versions",
  ];

  function dbName(db: DbStatus): string {
    const key = `db.key.${db.key}`;
    const translated = t(key);
    return translated === key ? db.label : translated;
  }

  function canUpdate(key: DbKey): boolean {
    return UPDATABLE.includes(key);
  }

  function isUpdating(key: DbKey): boolean {
    return updating.includes(key);
  }

  async function update(key: DbKey): Promise<void> {
    if (readOnly || isUpdating(key)) return;
    updating = [...updating, key];
    try {
      await getApi().updateDb(key);
      await app.refreshBootstrap();
      toasts.push(t("db.queued", { name: t(`db.key.${key}`) }), "success");
    } catch (error) {
      toasts.push(t("db.error", { message: errorMessage(error) }), "error");
    } finally {
      updating = updating.filter((item) => item !== key);
    }
  }
</script>

<div class="db-panel">
  {#if readOnly}
    <div class="read-only-banner">{t("db.read_only")}</div>
  {/if}

  <ul class="database-list">
    {#each dbs as db (db.key)}
      {@const updated = db.updated_at ?? 0}
      <li class="database-row">
        <div class="database-icon"><Icon name="database" size={18} /></div>
        <div class="database-text">
          <div class="database-name">{dbName(db)}</div>
          <div class="database-sub">
            <span>{t("db.version", { version: db.version })}</span>
            <span class="meta-sep">·</span>
            <span>{t("db.entries", { count: new Intl.NumberFormat(locale).format(db.entries) })}</span>
            <span class="meta-sep">·</span>
            <span>
              {updated > 0
                ? t("db.updated", { time: formatUnix(updated, locale) })
                : t("db.never")}
            </span>
          </div>
        </div>
        <button
          class="btn"
          disabled={readOnly || !canUpdate(db.key) || isUpdating(db.key)}
          title={canUpdate(db.key) ? undefined : t("db.update_unsupported")}
          onclick={() => void update(db.key)}
        >
          <Icon name="refresh" size={13} class={isUpdating(db.key) ? "spin" : ""} />
          {isUpdating(db.key) ? t("db.updating") : t("db.update")}
        </button>
      </li>
    {/each}
  </ul>
</div>
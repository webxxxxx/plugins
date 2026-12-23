<script lang="ts">
  let {
    open = false,
    listing = null,
    actions = {},
    onChoose = () => {},
    onCancel = () => {},
  }: {
    open?: boolean;
    listing?: Record<string, unknown> | null;
    actions?: { settingsDirectoryList?: (payload: Record<string, unknown>) => void };
    onChoose?: (path: string) => void;
    onCancel?: () => void;
  } = $props();
  const entries = $derived(
    Array.isArray(listing?.entries) ? (listing.entries as Record<string, unknown>[]) : [],
  );
  const currentPath = $derived(String(listing?.path ?? ""));
  const parent = $derived(typeof listing?.parent === "string" ? listing.parent : "");

  function navigate(path: string) {
    if (path === "") return;
    actions.settingsDirectoryList?.({ directory: path });
  }
</script>

{#if open}
  <div
    class="agent-picker-backdrop"
    role="dialog"
    aria-modal="true"
    aria-label="选择目录"
    tabindex="-1"
    onkeydown={(event) => {
      if (event.key === "Escape") onCancel();
    }}
    onclick={(event) => {
      if (event.target === event.currentTarget) onCancel();
    }}
  >
    <div class="agent-picker">
      <header>
        <h3>选择目录</h3>
        <button type="button" aria-label="关闭目录选择" onclick={onCancel}>关闭</button>
      </header>
      {#if listing?.error}
        <p class="agent-picker-error" role="alert">{String(listing.error)}</p>
      {/if}
      <div class="agent-picker-toolbar">
        <button type="button" disabled={parent === ""} onclick={() => navigate(parent)}>上一级</button>
        <span>{currentPath || "根目录"}</span>
      </div>
      <div class="agent-picker-list">
        {#each entries as entry (String(entry.path ?? entry.name ?? ""))}
          <button
            type="button"
            aria-label={`进入目录 ${String(entry.name ?? "")}`}
            onclick={() => navigate(String(entry.path ?? ""))}
          >{String(entry.name ?? "")}</button>
        {/each}
        {#if entries.length === 0}
          <p>没有子目录</p>
        {/if}
      </div>
      <footer>
        <button
          type="button"
          disabled={currentPath === ""}
          onclick={() => onChoose(currentPath)}
        >选择此目录</button>
        <button type="button" onclick={onCancel}>取消</button>
      </footer>
    </div>
  </div>
{/if}

<style>
  .agent-picker-backdrop { position: fixed; inset: 0; z-index: 50; display: flex; align-items: center; justify-content: center; background: rgba(15, 23, 42, 0.4); }
  .agent-picker { display: flex; flex-direction: column; gap: 8px; width: min(520px, calc(100vw - 32px)); max-height: calc(100vh - 64px); padding: 12px; border-radius: 10px; background: var(--wx-color-surface, #fff); }
  .agent-picker header { display: flex; justify-content: space-between; align-items: center; }
  .agent-picker h3 { margin: 0; font-size: 14px; }
  .agent-picker header button, .agent-picker footer button, .agent-picker-toolbar button { border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; padding: 4px 8px; background: var(--wx-color-surface, #fff); cursor: pointer; }
  .agent-picker-toolbar { display: flex; align-items: center; gap: 8px; font-size: 12px; }
  .agent-picker-toolbar span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .agent-picker-list { display: flex; flex-direction: column; gap: 2px; overflow: auto; min-height: 120px; max-height: 300px; padding: 4px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; }
  .agent-picker-list button { text-align: left; border: 0; border-radius: 6px; padding: 6px 8px; background: transparent; cursor: pointer; color: inherit; }
  .agent-picker-list button:hover { background: var(--wx-color-surface-2, #f1f5f9); }
  .agent-picker-list p { margin: 8px; color: var(--wx-color-muted, #64748b); font-size: 12px; }
  .agent-picker footer { display: flex; justify-content: flex-end; gap: 8px; }
  .agent-picker-error { margin: 0; color: var(--wx-color-danger-text, #b91c1c); font-size: 12px; }
</style>

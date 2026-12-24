<script lang="ts">
  type Suggestion = Record<string, unknown>;

  let {
    group = null,
    enabled = true,
    actions = {},
  }: {
    group?: Record<string, unknown> | null;
    enabled?: boolean;
    actions?: { select?: (payload: Record<string, unknown>) => void };
  } = $props();

  let dismissedId = $state("");
  const groupId = $derived(
    group !== null && typeof group === "object" ? String(group.callId ?? "") : "",
  );
  const items = $derived(
    group !== null && typeof group === "object" && Array.isArray(group.items)
      ? (group.items as Suggestion[])
      : [],
  );
  const visible = $derived(
    enabled && groupId !== "" && items.length > 0 && dismissedId !== groupId,
  );

  function label(value: unknown): string {
    return value === null || value === undefined ? "" : String(value);
  }

  function choose(item: Suggestion): void {
    const prompt = label(item.prompt);
    if (prompt === "") return;
    dismissedId = groupId;
    actions.select?.({ prompt });
  }
</script>

{#if visible}
  <div class="agent-suggestions">
    <div class="agent-suggestion-group" role="group" aria-label="下一步建议">
      {#each items as item, index (label(item.intro) || String(index))}
        <div class="agent-suggestion-pill-wrap">
          <button
            type="button"
            class="agent-suggestion-pill"
            title={label(item.prompt)}
            onclick={() => choose(item)}
          >{label(item.intro) || label(item.prompt)}</button>
          <div class="agent-suggestion-pop" role="tooltip">
            {#each [["推荐分", label(item.priority)], ["理由", label(item.reason)], ["优点", label(item.gain)], ["缺点", label(item.cost)]] as [key, value]}
              <div class="agent-suggestion-pop-row">
                <span class="agent-suggestion-pop-label">{key}</span>
                <span class="agent-suggestion-pop-value">{value}</span>
              </div>
            {/each}
          </div>
        </div>
      {/each}
      <button
        type="button"
        class="agent-suggestion-close"
        title="关闭下一步建议"
        aria-label="关闭下一步建议"
        onclick={() => (dismissedId = groupId)}
      >×</button>
    </div>
  </div>
{/if}

<style>
  .agent-suggestions { display: flex; justify-content: center; width: 100%; margin: 0 0 4px; padding: 2px 4px 0; box-sizing: border-box; overflow: visible; }
  .agent-suggestion-group { position: relative; display: flex; flex-wrap: wrap; align-items: center; justify-content: center; gap: 8px; max-width: 100%; }
  .agent-suggestion-pill-wrap { position: relative; display: inline-flex; max-width: 100%; }
  .agent-suggestion-pill { max-width: min(300px, 80vw); padding: 5px 12px; border: 1px solid #d9dfe8; border-radius: 999px; background: #f8fafc; color: #374151; font: inherit; font-size: 12px; line-height: 1.5; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; cursor: pointer; box-shadow: 0 1px 2px rgba(15, 23, 42, .04); }
  .agent-suggestion-pill:hover, .agent-suggestion-pill:focus-visible { border-color: #93b4ef; background: #eff6ff; color: #1d4ed8; box-shadow: 0 2px 8px rgba(37, 99, 235, .12); outline: none; }
  .agent-suggestion-pop { position: absolute; bottom: calc(100% + 8px); left: 50%; z-index: 30; display: block; width: max-content; max-width: min(320px, calc(100vw - 32px)); padding: 10px 12px; border: 1px solid #dbe1ea; border-radius: 12px; background: #ffffff; color: #1f2937; box-shadow: 0 10px 28px rgba(15, 23, 42, .14), 0 2px 6px rgba(15, 23, 42, .08); font-size: 12px; line-height: 1.5; text-align: left; white-space: normal; opacity: 0; visibility: hidden; pointer-events: none; transform: translateX(-50%) translateY(3px); }
  .agent-suggestion-pill-wrap:hover .agent-suggestion-pop, .agent-suggestion-pill-wrap:focus-within .agent-suggestion-pop { opacity: 1; visibility: visible; transform: translateX(-50%) translateY(0); }
  .agent-suggestion-pop-row { display: grid; grid-template-columns: 3.5em auto; column-gap: 8px; align-items: baseline; }
  .agent-suggestion-pop-row + .agent-suggestion-pop-row { margin-top: 4px; }
  .agent-suggestion-pop-label { color: #6b7280; font-weight: 600; }
  .agent-suggestion-pop-value { min-width: 0; white-space: normal; word-break: break-word; }
  .agent-suggestion-close { border: 0; border-radius: 999px; background: transparent; color: #6b7280; padding: 4px 8px; font: inherit; font-size: 15px; line-height: 1; cursor: pointer; }
  .agent-suggestion-close:hover, .agent-suggestion-close:focus-visible { background: #f1f5f9; color: #1f2937; outline: none; }
  :global(html[data-theme="dark"]) .agent-suggestion-pill { border-color: #2b3a52; background: #111827; color: #cbd5e1; }
  :global(html[data-theme="dark"]) .agent-suggestion-pill:hover, :global(html[data-theme="dark"]) .agent-suggestion-pill:focus-visible { border-color: #3f6bb5; background: #172238; color: #93c5fd; }
  :global(html[data-theme="dark"]) .agent-suggestion-pop { border-color: #2b3a52; background: #111827; color: #e2e8f0; box-shadow: 0 10px 28px rgba(0, 0, 0, .45); }
  :global(html[data-theme="dark"]) .agent-suggestion-pop-label { color: #94a3b8; }
  :global(html[data-theme="dark"]) .agent-suggestion-close { color: #94a3b8; }
  :global(html[data-theme="dark"]) .agent-suggestion-close:hover { background: #1c2c4a; color: #e2e8f0; }
</style>

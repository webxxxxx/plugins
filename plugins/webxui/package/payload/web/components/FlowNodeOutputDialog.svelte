<script lang="ts">
  import { onMount } from "svelte";
  import type { JsonValue } from "../shared/json";
  import type { RunNodeProgress } from "./internal/platform/run-types";
  import FlowOutputValue from "./FlowOutputValue.svelte";
  import { trapTabKey } from "./focus";

  interface Props {
    readonly node: RunNodeProgress;
    readonly statusLabel: string;
    readonly loadOutput: (nodeId: string) => Promise<JsonValue | null>;
    readonly loadSchema: (nodeId: string) => Promise<JsonValue>;
    readonly onClose: () => void;
  }

  let { node, statusLabel, loadOutput, loadSchema, onClose }: Props = $props();

  let title = $state("");
  let loading = $state(true);
  let error = $state<string | null>(null);
  let value = $state<JsonValue | null>(null);
  let schema = $state<unknown>({});

  let closeButton: HTMLButtonElement | undefined = $state();

  const nodeTitle = $derived(title || node.desc || node.id);

  onMount(() => {
    closeButton?.focus();
  });

  $effect(() => {
    const id = node.id;
    let cancelled = false;
    loading = true;
    error = null;
    value = null;
    schema = {};
    title = node.desc || node.id;
    void Promise.all([loadOutput(id), loadSchema(id)])
      .then(([output, outputSchema]) => {
        if (cancelled) return;
        value = output;
        schema = outputSchema;
      })
      .catch((reason: unknown) => {
        if (!cancelled) error = reason instanceof Error ? reason.message : String(reason);
      })
      .finally(() => {
        if (!cancelled) loading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  function onKeydown(event: KeyboardEvent): void {
    if (event.key === "Escape") {
      event.preventDefault();
      onClose();
      return;
    }
    trapTabKey(event, event.currentTarget as HTMLElement);
  }
</script>

<div class="wx-output-overlay" role="presentation" onclick={(event) => {
  if (event.target === event.currentTarget) onClose();
}}>
  <div
    class="wx-output-dialog"
    role="dialog"
    aria-modal="true"
    aria-label={`${nodeTitle} 输出`}
    tabindex="-1"
    onkeydown={onKeydown}
  >
    <header class="wx-output-head">
      <div class="wx-output-title-wrap">
        <h3 class="wx-output-title">{nodeTitle}</h3>
        <span class="wx-output-status" data-output-status={node.state}>{statusLabel}</span>
      </div>
      <button
        bind:this={closeButton}
        type="button"
        class="wx-output-close"
        aria-label="关闭输出"
        onclick={onClose}
      >关闭</button>
    </header>
    <div class="wx-output-body">
      {#if loading}
        <p class="wx-output-hint">正在读取输出…</p>
      {:else if error !== null}
        <p class="wx-output-error" role="alert">读取输出失败：{error}</p>
      {:else if value === null}
        <p class="wx-output-hint">这个节点没有输出。</p>
      {:else}
        <FlowOutputValue {schema} {value} name={nodeTitle} />
      {/if}
    </div>
  </div>
</div>

<style>
  .wx-output-overlay {
    position: fixed;
    inset: 0;
    z-index: 1000;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: var(--wx-space-4);
    background: var(--wx-color-overlay, rgb(0 0 0 / 0.4));
  }
  .wx-output-dialog {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-3);
    width: min(760px, 96vw);
    max-height: 86vh;
    padding: var(--wx-space-4);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    box-shadow: var(--wx-shadow-sm);
    box-sizing: border-box;
  }
  .wx-output-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--wx-space-3);
  }
  .wx-output-title-wrap {
    display: flex;
    align-items: center;
    gap: var(--wx-space-2);
    min-width: 0;
  }
  .wx-output-title {
    margin: 0;
    font-size: var(--wx-font-size-md);
  }
  .wx-output-status {
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }
  .wx-output-close {
    flex: none;
    padding: 0 var(--wx-space-3);
    min-height: var(--wx-control-height-sm);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    font: inherit;
    font-size: var(--wx-font-size-sm);
    cursor: pointer;
  }
  .wx-output-body {
    overflow: auto;
    min-height: 0;
  }
  .wx-output-hint,
  .wx-output-error {
    margin: 0;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-sm);
  }
  .wx-output-error {
    color: var(--wx-color-danger-text);
  }
</style>

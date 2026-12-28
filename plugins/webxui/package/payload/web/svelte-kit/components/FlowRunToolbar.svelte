<script lang="ts">
  import { runChildStatusLabel, runStatusLabel } from "./internal/platform/run-labels";
  import type { RunUiState } from "./internal/platform/run-types";

  let {
    state,
    title,
    active,
    showReconnect,
    pending,
    onControl,
  }: {
    readonly state: RunUiState;
    readonly title: string;
    readonly active: boolean;
    readonly showReconnect: boolean;
    readonly pending: string;
    readonly onControl: (kind: "pause" | "resume" | "cancel") => void;
  } = $props();

  const statusLabel = $derived(runStatusLabel(state));
  const childLabel = $derived(
    state.child === null ? "" : runChildStatusLabel(state.child.status),
  );
</script>

<header class="wx-flow-head">
  <div class="wx-flow-heading">
    <h3 class="wx-flow-title">{title}</h3>
    <span class="wx-flow-status" role="status" aria-live="polite" data-run-status-label>
      {statusLabel}
    </span>
  </div>
  {#if state.runId !== null}
    <code class="wx-flow-run-id" data-run-id-text>{state.runId}</code>
  {/if}
</header>

{#if state.status === "idle"}
  <p class="wx-flow-idle">在入口表单填写并启动工作流后，这里会显示节点进度与当前表单。</p>
{/if}

{#if showReconnect}
  <p class="wx-flow-connection" role="status" data-run-connection={state.connection}>
    {state.connection === "reconnecting" ? "连接中断，正在重连…" : "正在连接运行事件流…"}
  </p>
{/if}

{#if state.child !== null}
  <p class="wx-flow-child" data-child-run={state.child.runId} data-child-status={state.child.status}>
    子工作流：<code>{state.child.runId}</code> · {childLabel}
    {#if state.child.waitId !== null}（wait_id：<code>{state.child.waitId}</code>）{/if}
  </p>
{/if}

{#if active}
  <div class="wx-flow-controls" data-run-controls>
    {#if state.status === "running"}
      <button
        type="button"
        class="wx-flow-control"
        data-run-action="pause"
        disabled={pending !== ""}
        onclick={() => onControl("pause")}
      >
        {pending === "pause" ? "暂停中…" : "暂停"}
      </button>
    {/if}
    {#if state.pauseReason === "manual"}
      <button
        type="button"
        class="wx-flow-control wx-flow-control-primary"
        data-run-action="continue"
        disabled={pending !== ""}
        onclick={() => onControl("resume")}
      >
        {pending === "resume" ? "继续中…" : "继续"}
      </button>
    {/if}
    <button
      type="button"
      class="wx-flow-control wx-flow-control-danger"
      data-run-action="cancel"
      disabled={pending !== ""}
      onclick={() => onControl("cancel")}
    >
      {pending === "cancel" ? "取消中…" : "取消运行"}
    </button>
  </div>
{/if}

<style>
  .wx-flow-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: var(--wx-space-2);
  }

  .wx-flow-heading {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--wx-space-2);
    min-width: 0;
  }

  .wx-flow-title {
    margin: 0;
    font-size: var(--wx-font-size-md);
    font-weight: var(--wx-font-weight-semibold);
    overflow-wrap: anywhere;
  }

  .wx-flow-status {
    padding: 0 var(--wx-space-2);
    border-radius: var(--wx-radius-full);
    background: var(--wx-color-surface-2);
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-flow-run-id {
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
    overflow-wrap: anywhere;
  }

  .wx-flow-idle,
  .wx-flow-connection,
  .wx-flow-child {
    margin: 0;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
    overflow-wrap: anywhere;
  }

  .wx-flow-connection {
    color: var(--wx-color-warning-text);
  }

  .wx-flow-controls {
    display: flex;
    flex-wrap: wrap;
    gap: var(--wx-space-2);
  }

  .wx-flow-control {
    min-height: var(--wx-control-height-sm);
    padding: 0 var(--wx-space-3);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    font: inherit;
    font-size: var(--wx-font-size-sm);
    cursor: pointer;
  }

  .wx-flow-control-primary {
    border-color: var(--wx-color-primary);
    background: var(--wx-color-primary);
    color: var(--wx-color-primary-contrast);
  }

  .wx-flow-control-danger {
    border-color: var(--wx-color-danger);
    color: var(--wx-color-danger-text);
  }

  .wx-flow-control:disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }
</style>

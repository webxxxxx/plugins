<script lang="ts">
  import type { RunNodeProgress, RunUiState } from "../runtime/run-types";

  let { state }: { readonly state: RunUiState } = $props();

  const KIND_LABELS: Readonly<Record<string, string>> = {
    task: "任务",
    value: "值",
    region: "区域",
    subflow: "子流程",
    recursion: "递归",
    human: "人工",
    wait: "等待",
    opaque: "不透明",
  };

  const STATE_LABELS: Readonly<Record<string, string>> = {
    pending: "待执行",
    started: "运行中",
    succeeded: "已完成",
    failed: "失败",
    skipped: "已跳过",
    cancelled: "已取消",
  };

  function kindLabel(kind: string): string {
    return KIND_LABELS[kind] ?? kind;
  }

  function stateLabel(status: string): string {
    return STATE_LABELS[status] ?? status;
  }

  function isAutoNode(node: RunNodeProgress): boolean {
    return node.kind !== "human" && node.kind !== "wait";
  }
</script>

{#if state.nodes.length > 0}
  <section class="wx-flow-progress" aria-label="节点进度">
    <h4 class="wx-flow-section-title">节点进度</h4>
    <ol class="wx-flow-nodes" data-run-nodes>
      {#each state.nodes as node (node.id)}
        <li
          class="wx-flow-node"
          class:is-current={node.id === state.currentNode}
          data-node-id={node.id}
          data-node-kind={node.kind}
          data-node-state={node.state}
          data-current={node.id === state.currentNode ? "true" : undefined}
        >
          <span class="wx-flow-node-head">
            <strong class="wx-flow-node-id">{node.id}</strong>
            <span class="wx-flow-node-kind">{kindLabel(node.kind)}</span>
            <span class="wx-flow-node-state" data-node-state-label>{stateLabel(node.state)}</span>
            {#if node.id === state.currentNode}
              <span class="wx-flow-current" aria-label="当前节点">当前</span>
            {/if}
          </span>
          {#if node.outputPreview !== null && node.outputPreview !== ""}
            <code class="wx-flow-node-output" data-node-output>{node.outputPreview}</code>
          {:else if isAutoNode(node) && node.state === "succeeded"}
            <span class="wx-flow-node-empty">无输出</span>
          {/if}
          {#if node.error !== null && node.error !== ""}
            <span class="wx-flow-node-error" data-node-error>{node.error}</span>
          {/if}
        </li>
      {/each}
    </ol>
  </section>
{/if}

{#if state.error !== null}
  <p class="wx-flow-run-error" role="alert" data-run-error>
    [{state.error.class}] {state.error.detail}
  </p>
{/if}

{#if state.actionError !== null}
  <p class="wx-flow-action-error" role="alert" data-action-error data-action-error-code={state.actionError.code}>
    [{state.actionError.code}] {state.actionError.message}{#if state.actionError.path !== undefined && state.actionError.path !== ""}（字段 {state.actionError.path}）{/if}
  </p>
{/if}

{#if state.outputPreview !== null}
  <section class="wx-flow-output" aria-label="结果预览" data-run-output>
    <h4 class="wx-flow-section-title">结果预览</h4>
    <pre class="wx-flow-output-text">{state.outputPreview}</pre>
  </section>
{/if}

<style>
  .wx-flow-progress,
  .wx-flow-output {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-2);
    min-width: 0;
  }

  .wx-flow-section-title {
    margin: 0;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
    font-weight: var(--wx-font-weight-medium);
  }

  .wx-flow-nodes {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-1);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .wx-flow-node {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-1);
    padding: var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    font-size: var(--wx-font-size-sm);
  }

  .wx-flow-node.is-current {
    border-color: var(--wx-color-primary);
    background: var(--wx-color-surface-2);
  }

  .wx-flow-node-head {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--wx-space-2);
  }

  .wx-flow-node-kind,
  .wx-flow-node-state {
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-flow-node[data-node-state="failed"] .wx-flow-node-state,
  .wx-flow-node-error {
    color: var(--wx-color-danger-text);
  }

  .wx-flow-node[data-node-state="succeeded"] .wx-flow-node-state {
    color: var(--wx-color-success);
  }

  .wx-flow-current {
    padding: 0 var(--wx-space-1);
    border-radius: var(--wx-radius-full);
    background: var(--wx-color-primary);
    color: var(--wx-color-primary-contrast);
    font-size: var(--wx-font-size-xs);
  }

  .wx-flow-node-output {
    overflow-wrap: anywhere;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
    white-space: pre-wrap;
  }

  .wx-flow-node-empty {
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-flow-run-error,
  .wx-flow-action-error {
    margin: 0;
    padding: var(--wx-space-2) var(--wx-space-3);
    border: 1px solid var(--wx-color-danger);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-danger-soft);
    color: var(--wx-color-danger-text);
    font-size: var(--wx-font-size-xs);
    overflow-wrap: anywhere;
  }

  .wx-flow-output-text {
    margin: 0;
    padding: var(--wx-space-2) var(--wx-space-3);
    overflow: auto;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface-2);
    font-size: var(--wx-font-size-xs);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
</style>

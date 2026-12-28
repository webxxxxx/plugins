<script lang="ts">
  import type { RunNodeProgress, RunUiState } from "./internal/platform/run-types";

  let {
    state,
    onNodeClick,
  }: {
    readonly state: RunUiState;
    readonly onNodeClick?: (node: RunNodeProgress) => void;
  } = $props();

  const KIND_LABELS: Readonly<Record<string, string>> = {
    task: "任务",
    value: "值",
    region: "区域",
    subflow: "子工作流",
    recursion: "递归",
    human: "人工",
    wait: "等待",
    opaque: "不透明",
  };

  const STATE_LABELS: Readonly<Record<string, string>> = {
    idle: "未执行",
    pending: "待重试",
    started: "运行中",
    succeeded: "成功",
    failed: "失败",
    skipped: "跳过",
    cancelled: "已取消",
  };

  function kindLabel(kind: string): string {
    return KIND_LABELS[kind] ?? kind;
  }

  function stateLabel(status: string): string {
    return STATE_LABELS[status] ?? status;
  }

  function nodeTitle(node: RunNodeProgress): string {
    return node.desc.trim() === "" ? node.id : node.desc;
  }

  /** 未执行/待重试/运行中/跳过/取消的节点没有输出，不打开输出弹框。 */
  function hasOutput(node: RunNodeProgress): boolean {
    return node.state === "succeeded" || node.state === "failed" || node.output !== null;
  }
</script>

{#if state.nodes.length > 0}
  <section class="wx-flow-progress" aria-label="节点进度">
    <h4 class="wx-flow-section-title">节点进度</h4>
    <ol class="wx-flow-nodes" data-run-nodes>
      {#each state.nodes as node (node.id)}
        <li>
          <button
            type="button"
            class="wx-flow-node"
            class:is-current={node.id === state.currentNode}
            data-node-id={node.id}
            data-node-kind={node.kind}
            data-node-state={node.state}
            data-current={node.id === state.currentNode ? "true" : undefined}
            disabled={!hasOutput(node)}
            title={
              hasOutput(node)
                ? `${nodeTitle(node)}：点击查看节点输出`
                : `${nodeTitle(node)}：尚未产生输出`
            }
            onclick={() => {
              if (hasOutput(node)) onNodeClick?.(node);
            }}
          >
            <span class="wx-flow-node-head">
              <strong class="wx-flow-node-id">{nodeTitle(node)}</strong>
              <span class="wx-flow-node-kind">{kindLabel(node.kind)}</span>
              <span class="wx-flow-node-state" data-node-state-label>{stateLabel(node.state)}</span>
              {#if node.id === state.currentNode}
                <span class="wx-flow-current" aria-label="当前节点">当前</span>
              {/if}
            </span>
            {#if node.error !== null && node.error !== ""}
              <span class="wx-flow-node-error" data-node-error>{node.error}</span>
            {/if}
          </button>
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
    width: 100%;
    padding: var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    color: inherit;
    font: inherit;
    font-size: var(--wx-font-size-sm);
    text-align: left;
    cursor: pointer;
  }

  .wx-flow-node:hover:not(:disabled) {
    border-color: var(--wx-color-primary);
  }

  .wx-flow-node:disabled {
    cursor: default;
    opacity: 0.72;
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

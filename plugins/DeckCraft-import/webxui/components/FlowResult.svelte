<script lang="ts">
  import { untrack } from "svelte";
  import { accessibilityAttributes } from "./accessibility";
  import { createFlowResultController } from "./internal/platform/flow-result-controller.svelte";
  import type { RunNodeProgress } from "./internal/platform/run-types";
  import type { JsonValue } from "../shared/json";
  import FlowNodeOutputDialog from "./internal/FlowNodeOutputDialog.svelte";
  import FlowRunForm from "./internal/FlowRunForm.svelte";
  import FlowRunProgress from "./internal/FlowRunProgress.svelte";
  import FlowRunToolbar from "./internal/FlowRunToolbar.svelte";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    runId = "",
    style,
    width,
    height,
    minWidth,
    minHeight,
    maxWidth,
    maxHeight,
    grow,
    shrink,
    basis,
    alignSelf,
    order,
    widthPercent,
    heightPercent,
    a11y,
    ...rest
  }: {
    /** 要展示的 run id；通常来自 flow.start 结果 `{ path: "/flow/address/<flow>/runId" }`。 */
    readonly runId?: string | null;
    readonly style?: unknown;
    readonly a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const run = untrack(() => createFlowResultController());
  let selectedNode = $state<RunNodeProgress | null>(null);

  $effect(() => {
    run.setRunId(typeof runId === "string" ? runId : "");
  });

  $effect(() => {
    return () => run.stop();
  });

  const NODE_STATE_LABELS: Readonly<Record<string, string>> = {
    idle: "未执行",
    pending: "待重试",
    started: "运行中",
    succeeded: "成功",
    failed: "失败",
    skipped: "跳过",
    cancelled: "已取消",
  };

  function nodeStatusLabel(state: string): string {
    return NODE_STATE_LABELS[state] ?? state;
  }

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
  const a11yAttributes = $derived(accessibilityAttributes(a11y));
  const title = $derived(run.state.title || run.state.flow || "工作流结果");
  const active = $derived(
    run.state.runId !== null &&
      run.state.status !== "succeeded" &&
      run.state.status !== "failed" &&
      run.state.status !== "cancelled",
  );
  const showReconnect = $derived(
    run.state.runId !== null &&
      (run.state.connection === "connecting" || run.state.connection === "reconnecting"),
  );
  const formKey = $derived(
    run.state.form === null
      ? ""
      : `${run.state.form.kind}:${run.state.form.nodeId ?? ""}:${run.state.form.waitId ?? ""}:${
          run.state.form.schema === null ? "" : JSON.stringify(run.state.form.schema)
        }`,
  );

  function submit(values: JsonValue): Promise<void> {
    return run.formAction("submit", values);
  }

  function signal(payload: JsonValue): Promise<void> {
    return run.formAction("signal", payload);
  }
</script>

<section
  {...rest}
  class="wx-flow-result"
  data-flow-result
  data-run-status={run.state.status}
  data-pause-reason={run.state.pauseReason ?? ""}
  data-run-id={run.state.runId ?? ""}
  data-current-node={run.state.currentNode ?? ""}
  style={inlineStyle}
  {...a11yAttributes}
  role={a11yAttributes["role"] ?? "region"}
  aria-label={a11yAttributes["aria-label"] ?? title}
>
  <FlowRunToolbar
    state={run.state}
    {title}
    {active}
    {showReconnect}
    pending={run.pending}
    onControl={(kind) => void run.control(kind)}
  />

  <FlowRunProgress
    state={run.state}
    onNodeClick={(node) => {
      if (node.state === "succeeded" || node.state === "failed" || node.output !== null) {
        selectedNode = node;
      }
    }}
  />

  {#if run.state.form !== null}
    {#key formKey}
      <FlowRunForm
        form={run.state.form}
        errors={run.state.fieldErrors}
        now={run.now}
        pending={run.pending}
        onSubmit={submit}
        onApprove={() => run.formAction("approve", null)}
        onSignal={signal}
      />
    {/key}
  {/if}

  {#if run.state.status === "succeeded" && run.state.outputPreview === null}
    <p class="wx-flow-empty" data-run-empty-output>工作流已完成（无输出）。</p>
  {/if}

  {#if selectedNode !== null}
    <FlowNodeOutputDialog
      node={selectedNode}
      statusLabel={nodeStatusLabel(selectedNode.state)}
      loadOutput={(nodeId) => run.loadNodeOutput(nodeId)}
      loadSchema={(nodeId) => run.loadNodeSchema(nodeId)}
      onClose={() => {
        selectedNode = null;
      }}
    />
  {/if}
</section>

<style>
  .wx-flow-result {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-3);
    min-width: 0;
    padding: var(--wx-space-3);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
  }

  .wx-flow-empty {
    margin: 0;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }
</style>

<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { createFlowRunController } from "../runtime/flow-run-controller.svelte";
  import type { JsonValue } from "../shared/json";
  import FlowRunForm from "./FlowRunForm.svelte";
  import FlowRunProgress from "./FlowRunProgress.svelte";
  import FlowRunToolbar from "./FlowRunToolbar.svelte";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    flow = "",
    version = null,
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
    /** 要匹配的 flow id（与生成表单里 flow.start 的 address 一致）。 */
    readonly flow?: string;
    /** 仅用于展示/恢复提示；运行状态以 run 快照为准。 */
    readonly version?: string | null;
    readonly style?: unknown;
    readonly a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  // 面板按 flow 实例创建一次；后续运行态以 run 快照为准，不随宿主 prop 重建。
  const run = untrack(() => createFlowRunController({ flow, version }));

  onMount(() => {
    run.start();
    return () => run.stop();
  });

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
  const a11yAttributes = $derived(accessibilityAttributes(a11y));
  const title = $derived(run.state.title || flow || "流程运行");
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
  class="wx-flow-run"
  data-flow-run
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

  <FlowRunProgress state={run.state} />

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
    <p class="wx-flow-empty" data-run-empty-output>流程已完成（无输出）。</p>
  {/if}
</section>

<style>
  .wx-flow-run {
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

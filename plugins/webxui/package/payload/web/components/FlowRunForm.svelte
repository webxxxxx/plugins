<script lang="ts">
  import { untrack } from "svelte";
  import { createFlowRunFormController } from "./internal/platform/flow-run-form-controller.svelte";
  import type { RunFormState } from "./internal/platform/run-types";
  import type { JsonValue } from "../shared/json";
  import SchemaFormField from "./SchemaFormField.svelte";

  interface Props {
    readonly form: RunFormState;
    readonly errors: Readonly<Record<string, string>>;
    readonly now: number;
    readonly pending: string;
    readonly onSubmit: (values: JsonValue) => Promise<void>;
    readonly onApprove: () => Promise<void>;
    readonly onSignal: (payload: JsonValue) => Promise<void>;
  }

  let { form, errors, now, pending, onSubmit, onApprove, onSignal }: Props = $props();

  // FlowResult 按表单 key 重挂本组件；初始值只取一次，lock/错误变化不重置输入。
  const formValues = untrack(() => createFlowRunFormController(form));
  const instanceId = $props.id();
  const payloadId = `wx-flow-payload-${instanceId}`;
  const mergedErrors = $derived({ ...errors, ...formValues.localErrors });
  const locked = $derived(form.lock);
  const disabled = $derived(locked === "disabled" || pending !== "");
  const readOnly = $derived(locked === "readonly");
  const remaining = $derived(
    form.deadlineMs === null ? null : Math.max(0, Math.ceil((form.deadlineMs - now) / 1000)),
  );

  async function submit(): Promise<void> {
    if (locked !== "editable" || pending !== "") return;
    await formValues.submit(form, { onSubmit, onApprove, onSignal });
  }

  async function approve(): Promise<void> {
    if (locked !== "editable" || pending !== "") return;
    await formValues.approve(form, { onSubmit, onApprove, onSignal });
  }
</script>

{#if form.kind === "wait_duration"}
  <div class="wx-flow-wait" role="status" data-run-wait-duration data-form-lock={locked}>
    <span>等待中 · 剩余 {remaining ?? 0} 秒</span>
  </div>
{:else if form.kind === "gate"}
  <div class="wx-flow-form" data-run-form data-form-kind="gate" data-form-lock={locked}>
    <p class="wx-flow-form-hint">该节点等待人工审批。</p>
    {#if locked !== "readonly"}
      <div class="wx-flow-actions">
        <button
          type="button"
          class="wx-flow-btn wx-flow-btn-primary"
          data-run-action="approve"
          disabled={locked === "disabled" || pending !== ""}
          onclick={() => void approve()}
        >
          {pending === "approve" ? "审批中…" : "批准"}
        </button>
      </div>
    {/if}
  </div>
{:else}
  <form
    class="wx-flow-form"
    data-run-form
    data-form-kind={form.kind}
    data-form-lock={locked}
    novalidate
    onsubmit={(event) => {
      event.preventDefault();
      void submit();
    }}
  >
    {#if form.schema !== null}
      <SchemaFormField
        schema={form.schema}
        value={formValues.values}
        path=""
        name={form.kind === "human" ? "人工输入" : "信号内容"}
        root={true}
        disabled={locked === "disabled"}
        readOnly={locked === "readonly"}
        errors={mergedErrors}
        onChange={(path, next) => formValues.setValue(path, next)}
      />
    {:else if form.kind === "wait_signal"}
      <label class="wx-flow-field-label" for={payloadId}>信号 payload（JSON）</label>
      <textarea
        id={payloadId}
        class="wx-flow-payload"
        rows={3}
        value={formValues.rawPayload}
        disabled={locked === "disabled"}
        readonly={readOnly}
        aria-invalid={formValues.localMessage !== "" ? "true" : undefined}
        oninput={(event) => formValues.setRawPayload(event.currentTarget.value)}
      ></textarea>
    {:else}
      <p class="wx-flow-form-hint">无可填字段。</p>
    {/if}
    {#if formValues.localMessage !== ""}
      <p class="wx-flow-error" role="alert" data-form-error>{formValues.localMessage}</p>
    {/if}
    {#if locked !== "readonly"}
      <div class="wx-flow-actions">
        <button
          type="submit"
          class="wx-flow-btn wx-flow-btn-primary"
          data-run-action={form.kind === "human" ? "submit" : "signal"}
          disabled={disabled}
        >
          {pending === "submit" || pending === "signal"
            ? "提交中…"
            : form.kind === "human"
              ? "提交"
              : "发送信号"}
        </button>
      </div>
    {/if}
  </form>
{/if}

<style>
  .wx-flow-form {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-3);
    min-width: 0;
  }

  .wx-flow-form-hint {
    margin: 0;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-sm);
  }

  .wx-flow-wait {
    padding: var(--wx-space-2) var(--wx-space-3);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface-2);
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
  }

  .wx-flow-field-label {
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
    font-weight: var(--wx-font-weight-medium);
  }

  .wx-flow-payload {
    box-sizing: border-box;
    width: 100%;
    min-height: 80px;
    padding: var(--wx-space-2);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    font: inherit;
    font-size: var(--wx-font-size-sm);
    resize: vertical;
  }

  .wx-flow-payload:disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }

  .wx-flow-actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--wx-space-2);
  }

  .wx-flow-btn {
    min-height: var(--wx-control-height-sm);
    padding: 0 var(--wx-space-3);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    font: inherit;
    font-size: var(--wx-font-size-sm);
    font-weight: var(--wx-font-weight-medium);
    cursor: pointer;
  }

  .wx-flow-btn-primary {
    border-color: var(--wx-color-primary);
    background: var(--wx-color-primary);
    color: var(--wx-color-primary-contrast);
  }

  .wx-flow-btn:disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }

  .wx-flow-error {
    margin: 0;
    color: var(--wx-color-danger-text);
    font-size: var(--wx-font-size-xs);
    overflow-wrap: anywhere;
  }
</style>

<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { approvalViews, type ApprovalView } from "./conversation/transforms";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  type Handler = (context?: Record<string, unknown>) => void;

  let {
    items,
    approvals,
    disabled = false,
    actions = {},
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
    items?: unknown;
    approvals?: unknown;
    disabled?: boolean;
    actions?: Record<string, Handler>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  const list = $derived<ApprovalView[]>(approvalViews(items, approvals));

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );

  function permissionLabel(permission: string): string {
    if (permission === "execute") return "执行命令";
    if (permission === "write") return "写入工作区";
    if (permission === "read_only" || permission === "read") return "只读";
    return permission;
  }

  function decide(view: ApprovalView, decision: "approve" | "deny"): void {
    if (disabled || view.state !== "pending") return;
    actions[decision]?.({ id: view.id, title: view.title, permission: view.permission });
  }
</script>

<div
  {...rest}
  {...accessibilityAttributes(a11y)}
  class="wx-approval-list"
  role="list"
  aria-label="待审批列表"
  style={inlineStyle}
>
  {#if list.length === 0}
    <div class="wx-approval-empty">暂无待审批</div>
  {:else}
    {#each list as item (item.id)}
      <article class="wx-approval" data-approval-id={item.id} data-state={item.state} role="listitem">
        <div class="wx-approval-head">
          <span class="wx-approval-title">{item.title}</span>
          <span class="wx-approval-permission">{permissionLabel(item.permission)}</span>
        </div>
        {#if item.note !== ""}
          <p class="wx-approval-note">{item.note}</p>
        {/if}
        {#if item.arguments !== ""}
          <pre class="wx-approval-args">{item.arguments}</pre>
        {/if}
        {#if item.state !== "pending"}
          <div class="wx-approval-state" role="status">
            {item.state === "approved" ? "已批准" : "已拒绝"}
          </div>
        {/if}
        <div class="wx-approval-actions">
          <button
            type="button"
            data-approval-approve
            disabled={disabled || item.state !== "pending"}
            aria-label={`批准 ${item.title}`}
            onclick={() => decide(item, "approve")}
          >批准</button>
          <button
            type="button"
            data-approval-deny
            disabled={disabled || item.state !== "pending"}
            aria-label={`拒绝 ${item.title}`}
            onclick={() => decide(item, "deny")}
          >拒绝</button>
        </div>
      </article>
    {/each}
  {/if}
</div>

<style>
  .wx-approval-list {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-2);
    min-width: 0;
  }

  .wx-approval {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-2);
    min-width: 0;
    padding: var(--wx-space-2) var(--wx-space-3);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface-2);
  }

  .wx-approval-head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--wx-space-2);
  }

  .wx-approval-title {
    font-weight: var(--wx-font-weight-semibold);
  }

  .wx-approval-permission,
  .wx-approval-note,
  .wx-approval-state,
  .wx-approval-empty {
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-approval-note {
    margin: 0;
  }

  .wx-approval-args {
    margin: 0;
    padding: var(--wx-space-2);
    overflow: auto;
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    font-family: var(--wx-font-mono);
    font-size: var(--wx-font-size-xs);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .wx-approval-actions {
    display: flex;
    gap: var(--wx-space-2);
  }

  .wx-approval-actions button {
    min-height: var(--wx-control-height-sm);
    padding: 0 var(--wx-space-3);
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-1);
    background: var(--wx-color-surface);
    color: var(--wx-color-text);
    cursor: pointer;
    font: inherit;
    font-size: var(--wx-font-size-sm);
  }

  .wx-approval-actions button[data-approval-approve] {
    border-color: var(--wx-color-primary);
    background: var(--wx-color-primary);
    color: var(--wx-color-primary-contrast);
  }

  .wx-approval-actions button:disabled {
    opacity: var(--wx-disabled-opacity);
    cursor: not-allowed;
  }
</style>

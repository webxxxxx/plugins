<script lang="ts">
  interface Approval {
    readonly tool_call_id?: unknown;
    readonly tool_name?: unknown;
    readonly tool?: unknown;
    readonly prompt?: unknown;
    readonly description?: unknown;
    readonly arguments?: unknown;
    readonly permission?: unknown;
    readonly requires_write?: unknown;
  }

  let {
    approvals = [],
    actions = {},
  }: {
    approvals?: readonly Approval[];
    actions?: {
      approve?: (payload: Record<string, unknown>) => void;
      deny?: (payload: Record<string, unknown>) => void;
    };
  } = $props();
</script>

<section class="agent-approvals" aria-label="待审批">
  {#each Array.isArray(approvals) ? approvals : [] as approval (String(approval.tool_call_id ?? ""))}
    <article class="agent-approval" data-approval-id={String(approval.tool_call_id ?? "")}>
      <div class="agent-approval-head">
        <strong>{String(approval.tool ?? approval.tool_name ?? approval.tool_call_id ?? "tool")}</strong>
        {#if approval.permission !== undefined || approval.requires_write === true}
          <span class="agent-approval-meta">
            {String(approval.permission ?? "")}{approval.requires_write === true ? " 需要写权限" : ""}
          </span>
        {/if}
      </div>
      <p class:agent-approval-arguments={approval.description === undefined && approval.prompt === undefined}>{String(approval.description ?? approval.prompt ?? (approval.arguments === undefined ? "" : JSON.stringify(approval.arguments)))}</p>
      <div class="agent-approval-actions">
        <button
          type="button"
          onclick={() => actions.approve?.({ tool_call_id: String(approval.tool_call_id ?? "") })}
        >批准</button>
        <button
          type="button"
          onclick={() =>
            actions.approve?.({
              tool_call_id: String(approval.tool_call_id ?? ""),
              remember: true,
            })}
        >本会话始终允许</button>
        <button
          type="button"
          onclick={() => actions.deny?.({ tool_call_id: String(approval.tool_call_id ?? "") })}
        >拒绝</button>
      </div>
    </article>
  {/each}
</section>

<style>
  .agent-approvals { display: flex; flex-direction: column; gap: 10px; }
  .agent-approval {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px 14px;
    border: 1px solid var(--wx-color-border, #e5e7eb);
    border-radius: 12px;
    background: var(--wx-color-surface, #ffffff);
    box-shadow: 0 1px 2px rgba(15, 23, 42, 0.04);
  }
  .agent-approval-head { display: flex; align-items: baseline; flex-wrap: wrap; gap: 8px; }
  .agent-approval-head strong { font-size: 13px; font-weight: 600; color: var(--wx-color-text, #111827); }
  .agent-approval-meta { font-size: 12px; color: var(--wx-color-muted, #64748b); }
  .agent-approval > p {
    margin: 0;
    padding: 8px 10px;
    border-radius: 8px;
    background: var(--wx-color-surface-2, #f8fafc);
    color: var(--wx-color-text-secondary, #4b5563);
    font-size: 12px;
    line-height: 1.55;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .agent-approval > p.agent-approval-arguments {
    font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
    font-size: 11px;
  }
  .agent-approval-actions { display: flex; flex-wrap: wrap; gap: 8px; }
  .agent-approval-actions button {
    padding: 6px 12px;
    border: 1px solid var(--wx-color-border, #d0d5dd);
    border-radius: 8px;
    background: var(--wx-color-surface, #ffffff);
    color: var(--wx-color-text, #344054);
    font: inherit;
    font-size: 12px;
    line-height: 1.4;
    cursor: pointer;
  }
  .agent-approval-actions button:hover {
    border-color: #9db8e8;
    background: var(--wx-color-surface-2, #f4f8ff);
    color: #1d4ed8;
  }
  .agent-approval-actions button:first-child {
    border-color: #2563eb;
    background: #2563eb;
    color: #ffffff;
    font-weight: 600;
  }
  .agent-approval-actions button:first-child:hover {
    border-color: #1d4ed8;
    background: #1d4ed8;
    color: #ffffff;
  }
  .agent-approval-actions button:focus-visible { outline: 2px solid #93c5fd; outline-offset: 1px; }
</style>

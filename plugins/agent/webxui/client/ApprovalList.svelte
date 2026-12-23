<script lang="ts">
  interface Approval {
    readonly tool_call_id?: unknown;
    readonly tool_name?: unknown;
    readonly tool?: unknown;
    readonly prompt?: unknown;
    readonly description?: unknown;
    readonly arguments?: unknown;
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
      <strong>{String(approval.tool ?? approval.tool_name ?? approval.tool_call_id ?? "tool")}</strong>
      <p>{String(approval.description ?? approval.prompt ?? (approval.arguments === undefined ? "" : JSON.stringify(approval.arguments)))}</p>
      <div class="agent-approval-actions">
        <button
          type="button"
          onclick={() => actions.approve?.({ tool_call_id: String(approval.tool_call_id ?? "") })}
        >批准</button>
        <button
          type="button"
          onclick={() => actions.deny?.({ tool_call_id: String(approval.tool_call_id ?? "") })}
        >拒绝</button>
      </div>
    </article>
  {/each}
</section>

<style>
  .agent-approvals { display: flex; flex-direction: column; gap: 8px; }
  .agent-approval { padding: 8px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 8px; }
  .agent-approval-actions { display: flex; gap: 8px; }
</style>

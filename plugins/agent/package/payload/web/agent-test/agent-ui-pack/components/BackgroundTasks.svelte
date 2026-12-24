<script lang="ts">
  import AgentIcon from "./AgentIcon.svelte";

  type Item = Record<string, unknown>;

  let {
    tasks = [],
    jobs = [],
    jobOutputs = {},
    icon = false,
    actions = {},
  }: {
    tasks?: readonly Item[];
    jobs?: readonly Item[];
    jobOutputs?: Record<string, unknown>;
    icon?: boolean;
    actions?: {
      jobsRefresh?: (payload?: Record<string, unknown>) => void;
      jobOutput?: (payload: Record<string, unknown>) => void;
      jobKill?: (payload: Record<string, unknown>) => void;
      jobRemove?: (payload: Record<string, unknown>) => void;
      tasksClear?: (payload?: Record<string, unknown>) => void;
    };
  } = $props();
  let open = $state(false);
  const total = $derived(tasks.length + jobs.length);
  const hasCompleted = $derived(
    tasks.some((task) => task.status !== "running") ||
      jobs.some((job) => job.status !== "running" && job.status !== "stopping"),
  );

  function jobRunning(job: Item): boolean {
    return job.status === "running" || job.status === "stopping";
  }

  function jobCommand(job: Item): string {
    return Array.isArray(job.command) && job.command.length > 0
      ? job.command.join(" ")
      : String(job.id ?? "");
  }
</script>

{#if icon || total > 0}
<div class="agent-tasks" class:is-header={icon}>
  {#if icon}
    <button
      type="button"
      class="agent-header-icon agent-header-tasks"
      aria-label="查看后台任务"
      title="查看后台任务"
      aria-expanded={open}
      onclick={() => (open = !open)}
    >
      <AgentIcon name="taskList" size={18} />
      <span class="agent-header-count">{total}</span>
    </button>
  {:else}
    <button
      type="button"
      aria-label="查看后台任务"
      aria-expanded={open}
      onclick={() => (open = !open)}
    >后台任务 ({total})</button>
  {/if}
  {#if open}
    <section class="agent-tasks-panel" aria-label="后台任务列表">
      <header>
        <h3>后台任务</h3>
        <button type="button" onclick={() => actions.jobsRefresh?.({})}>刷新</button>
        <button
          type="button"
          disabled={!hasCompleted}
          onclick={() => actions.tasksClear?.({})}
        >清空已完成</button>
      </header>
      {#if total === 0}
        <p class="agent-tasks-empty">暂无后台任务</p>
      {/if}
      {#each tasks as task (String(task.id ?? ""))}
        <article class="agent-task-row" data-task-id={String(task.id ?? "")}>
          <strong>{String(task.label ?? task.id ?? "任务")}</strong>
          <span>{String(task.status ?? "")}{task.detail ? ` · ${String(task.detail)}` : ""}</span>
        </article>
      {/each}
      {#if jobs.length > 0}
        <h4>后台命令</h4>
      {/if}
      {#each jobs as job (String(job.id ?? ""))}
        {@const id = String(job.id ?? "")}
        <article class="agent-task-row" data-job-id={id}>
          <strong>{jobCommand(job)}</strong>
          <span>
            {job.status === "running"
              ? "运行中"
              : job.status === "stopping"
                ? "停止中"
                : "已结束"}{job.exit_code !== null && job.exit_code !== undefined
              ? ` · exit ${String(job.exit_code)}`
              : ""}{job.stdout_truncated === true ? " · 输出已截断" : ""}
          </span>
          <div class="agent-task-actions">
            {#if jobRunning(job)}
              <button
                type="button"
                aria-label={`停止任务 ${id}`}
                onclick={() => actions.jobKill?.({ id })}
              >停止</button>
            {:else}
              <button
                type="button"
                aria-label={`移除任务 ${id}`}
                onclick={() => actions.jobRemove?.({ id })}
              >移除</button>
            {/if}
            <button
              type="button"
              aria-label={`查看输出 ${id}`}
              onclick={() => actions.jobOutput?.({ id })}
            >输出</button>
          </div>
          {#if typeof jobOutputs[id] === "string"}
            <pre class="agent-task-output">{String(jobOutputs[id])}</pre>
          {/if}
        </article>
      {/each}
    </section>
  {/if}
</div>
{/if}

<style>
  .agent-tasks { padding: 0 8px; font-size: var(--wx-font-size-xs, 12px); }
  .agent-tasks > button { border: 0; border-radius: 6px; padding: 4px 8px; background: transparent; color: var(--wx-color-muted, #64748b); cursor: pointer; font: inherit; }
  .agent-tasks-panel { margin-top: 4px; padding: 8px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 8px; background: var(--wx-color-surface, #fff); }
  .agent-tasks-panel header { display: flex; align-items: center; gap: 6px; }
  .agent-tasks-panel h3, .agent-tasks-panel h4 { margin: 0; font-size: 13px; }
  .agent-tasks-panel header h3 { margin-right: auto; }
  .agent-tasks-panel h4 { margin-top: 8px; }
  .agent-tasks-panel button { border: 0; border-radius: 6px; padding: 4px 8px; background: transparent; color: var(--wx-color-primary, #2563eb); cursor: pointer; font: inherit; }
  .agent-tasks-panel button:disabled { opacity: 0.45; cursor: not-allowed; }
  .agent-tasks-empty { margin: 6px 0 0; color: var(--wx-color-muted, #64748b); }
  .agent-task-row { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; margin-top: 6px; padding: 6px 8px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 6px; }
  .agent-task-row span { color: var(--wx-color-muted, #64748b); }
  .agent-task-actions { display: flex; gap: 4px; margin-left: auto; }
  .agent-task-output { flex-basis: 100%; margin: 4px 0 0; padding: 6px; max-height: 160px; overflow: auto; border-radius: 6px; background: var(--wx-color-surface-2, #f8fafc); white-space: pre-wrap; word-break: break-word; }
  .agent-tasks.is-header { position: relative; padding: 0; }
  .agent-tasks.is-header > button { padding: 0; }
  .agent-tasks.is-header .agent-tasks-panel { position: absolute; right: 0; top: calc(100% + 6px); z-index: 80; width: min(360px, 85vw); max-height: 60vh; overflow: auto; margin-top: 0; box-shadow: 0 10px 30px rgba(15, 23, 42, 0.18); }
</style>

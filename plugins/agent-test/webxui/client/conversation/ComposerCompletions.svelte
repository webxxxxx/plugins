<script lang="ts">
  import type { CompletionCandidate, CompletionSession } from "./completion";

  let {
    session,
    activeIndex,
    listboxId,
    optionId,
    onChoose,
  }: {
    session: CompletionSession;
    activeIndex: number;
    listboxId: string;
    optionId: (index: number) => string;
    onChoose: (candidate: CompletionCandidate) => void;
  } = $props();
</script>

<div class="wx-composer-completions" role="listbox" id={listboxId} aria-label="补全候选">
  {#each session.candidates as candidate, index (candidate.id)}
    <button
      type="button"
      role="option"
      id={optionId(index)}
      aria-selected={index === activeIndex}
      class:is-active={index === activeIndex}
      onmousedown={(event) => event.preventDefault()}
      onclick={() => onChoose(candidate)}
    >
      <span>{candidate.label}</span>
      {#if candidate.description !== undefined}
        <span class="wx-composer-description">{candidate.description}</span>
      {/if}
    </button>
  {/each}
</div>

<style>
  .wx-composer-completions { position: absolute; left: 8px; right: 8px; bottom: calc(100% + 4px); display: flex; flex-direction: column; max-height: 220px; overflow: auto; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 8px; background: var(--wx-color-surface, #ffffff); z-index: 2; }
  .wx-composer-completions button { text-align: left; padding: 6px 10px; background: transparent; display: flex; gap: 8px; border: 0; cursor: pointer; font: inherit; }
  .wx-composer-completions button.is-active { background: var(--wx-color-surface-2, #f1f5f9); }
  .wx-composer-description { color: var(--wx-color-muted, #64748b); }
</style>

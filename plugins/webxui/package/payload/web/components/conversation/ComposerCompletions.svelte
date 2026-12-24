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
  .wx-composer-completions { position: absolute; left: var(--wx-space-2); right: var(--wx-space-2); bottom: calc(100% + var(--wx-space-1)); display: flex; flex-direction: column; max-height: 220px; overflow: auto; border: 1px solid var(--wx-color-border); border-radius: var(--wx-radius-2); background: var(--wx-color-surface); z-index: 2; }
  .wx-composer-completions button { text-align: left; padding: var(--wx-space-1) var(--wx-space-2); background: transparent; display: flex; gap: var(--wx-space-2); border: 0; cursor: pointer; font: inherit; }
  .wx-composer-completions button.is-active { background: var(--wx-color-surface-2); }
  .wx-composer-description { color: var(--wx-color-muted); }
</style>

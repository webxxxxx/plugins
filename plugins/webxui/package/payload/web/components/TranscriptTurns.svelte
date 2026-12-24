<script lang="ts">
  type TurnItem = { turn: number; prompt: string; response: string };

  let {
    turns = [],
    activeTurn = null,
    onSelect,
  }: {
    turns?: readonly TurnItem[];
    activeTurn?: number | null;
    onSelect?: (turnNumber: number) => void;
  } = $props();
</script>

{#if turns.length >= 2}
  <nav class="wx-transcript-turns" aria-label="对话历史导航">
    {#each turns as turn (turn.turn)}
      <button
        type="button"
        class="wx-transcript-turn"
        class:is-active={activeTurn === turn.turn}
        aria-current={activeTurn === turn.turn ? "true" : undefined}
        aria-label={`跳到第 ${turn.turn} 轮`}
        title={turn.prompt || turn.response || `第 ${turn.turn} 轮`}
        onclick={() => onSelect?.(turn.turn)}
      ></button>
    {/each}
  </nav>
{/if}

<style>
  .wx-transcript-turns { position: absolute; top: 50%; right: 18px; z-index: 20; width: 28px; max-height: min(100%, 420px); transform: translateY(-50%); display: flex; flex-direction: column; align-items: center; gap: 0; overflow-y: auto; overscroll-behavior: contain; padding: 6px 0; border-radius: 0; background: transparent; scrollbar-width: none; pointer-events: auto; }
  .wx-transcript-turns::-webkit-scrollbar { display: none; }
  .wx-transcript-turn { position: relative; flex: 0 0 10px; width: 28px; height: 10px; padding: 0; border: 0; border-radius: 8px; background: none; cursor: pointer; }
  .wx-transcript-turn::before { content: ""; position: absolute; top: 50%; right: 0; width: 20px; height: 2px; border-radius: 2px; background: #cfd5de; transform: translateY(-50%) scaleX(0.6); transform-origin: right center; transition: transform 140ms, background-color 140ms; }
  .wx-transcript-turn.is-active::before { transform: translateY(-50%) scaleX(1); background: #1b1b1c; }
  .wx-transcript-turn:hover::before, .wx-transcript-turn:focus-visible::before { transform: translateY(-50%) scaleX(0.9); background: #6b7280; }
  .wx-transcript-turn.is-active:hover::before, .wx-transcript-turn.is-active:focus-visible::before { transform: translateY(-50%) scaleX(1); background: #1b1b1c; }
  .wx-transcript-turn:focus-visible { outline: 1px solid #2563eb; outline-offset: -1px; }
  @media (max-width: 760px) { .wx-transcript-turns { display: none; } }
</style>

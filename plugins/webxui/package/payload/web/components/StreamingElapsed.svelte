<script lang="ts">
  import { formatElapsedDuration } from "./conversation/elapsed";

  let { startedAt }: { startedAt?: number } = $props();
  const mountedAt = Date.now();
  let now = $state(Date.now());
  const start = $derived(startedAt ?? mountedAt);

  $effect(() => {
    now = Math.max(start, Date.now());
    const timer = setInterval(() => {
      now = Date.now();
    }, 1000);
    return () => clearInterval(timer);
  });

  const elapsed = $derived(Math.max(0, now - start));
  const text = $derived(`用时 ${formatElapsedDuration(elapsed)} …`);
</script>

<span class="wx-streaming-elapsed" role="timer" title="本轮已用时间">
  <svg viewBox="0 0 24 24" aria-hidden="true">
    <path d="M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18ZM12 7v5l3 2" />
  </svg>
  <span>{text}</span>
</span>

<style>
  .wx-streaming-elapsed { display: inline-flex; align-items: center; gap: 6px; margin-top: 8px; padding: 2px 0 4px; color: var(--wx-color-primary); font-size: 12px; line-height: 1.5; animation: wx-streaming-elapsed-pulse 1.6s ease-in-out infinite; }
  .wx-streaming-elapsed svg { flex: 0 0 auto; width: 13px; height: 13px; fill: none; stroke: currentColor; stroke-width: 1.8; stroke-linecap: round; stroke-linejoin: round; }
  @keyframes wx-streaming-elapsed-pulse { 0%, 100% { opacity: 0.55; } 50% { opacity: 1; } }
  @media (prefers-reduced-motion: reduce) { .wx-streaming-elapsed { animation: none; } }
</style>

<script lang="ts">
  let {
    unread = 0,
    onclick,
  }: {
    unread?: number;
    onclick: () => void;
  } = $props();
</script>

<button
  type="button"
  class="wx-transcript-unread"
  aria-label={unread > 0 ? `回到底部（${unread} 条新消息）` : "回到底部"}
  title="回到底部"
  {onclick}
>
  <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
    <path d="M6 9l6 6 6-6"></path>
  </svg>
  {#if unread > 0}<span class="wx-transcript-unread-count">{unread}</span>{/if}
</button>

<style>
  .wx-transcript-unread { position: absolute; right: 16px; bottom: 10px; z-index: 2; display: inline-flex; align-items: center; justify-content: center; width: 30px; height: 30px; padding: 0; border: 1px solid var(--wx-color-border); border-radius: var(--wx-radius-full); background: var(--wx-color-surface); color: var(--wx-color-muted); box-shadow: 0 6px 18px rgba(15, 23, 42, 0.14); cursor: pointer; }
  .wx-transcript-unread:hover { background: var(--wx-color-info-soft, #f2f6ff); color: var(--wx-color-primary); border-color: var(--wx-color-primary); }
  .wx-transcript-unread svg { flex: 0 0 auto; }
  .wx-transcript-unread-count { position: absolute; top: -6px; right: -6px; min-width: 16px; height: 16px; padding: 0 3px; border-radius: var(--wx-radius-full); background: var(--wx-color-primary); color: var(--wx-color-primary-contrast, #fff); font-size: 10px; line-height: 16px; text-align: center; }
</style>

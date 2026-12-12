<script>
  let { label = "状态", tone = "ok", children } = $props();
</script>

<span class="wx-status-pill" data-tone={tone}>
  <img class="wx-status-pill-icon" src="./assets/star.svg" alt="" />
  <span>{label}</span>
  {#if children}{@render children()}{/if}
</span>

<style>
  .wx-status-pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 3px 10px;
    border-radius: 999px;
    background: var(--wx-color-success-soft, #dcfce7);
    color: var(--wx-color-success-text, #166534);
    font: 600 12px/1.6 system-ui, sans-serif;
  }
  .wx-status-pill[data-tone="warn"] {
    background: var(--wx-color-warning-soft, #fef3c7);
    color: var(--wx-color-warning-text, #92400e);
  }
  .wx-status-pill[data-tone="bad"] {
    background: var(--wx-color-danger-soft, #fee2e2);
    color: var(--wx-color-danger-text, #b91c1c);
  }
  .wx-status-pill-icon {
    width: 12px;
    height: 12px;
  }
</style>

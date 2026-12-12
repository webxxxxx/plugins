<script>
  let { value = 62, caption = "使用率" } = $props();
</script>

<div class="wx-gauge" style="--value:{value}%">
  <div class="wx-gauge-ring"><span>{value}%</span></div>
  <span class="wx-gauge-caption">{caption}</span>
</div>

<style>
  .wx-gauge {
    display: inline-flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    font: 600 12px/1.4 system-ui, sans-serif;
    color: var(--wx-color-text, #111827);
  }
  .wx-gauge-ring {
    display: grid;
    place-items: center;
    width: 84px;
    height: 84px;
    border-radius: 50%;
    background: conic-gradient(var(--wx-color-primary, #2563eb) var(--value), #e5e7eb 0);
  }
  .wx-gauge-ring span {
    display: grid;
    place-items: center;
    width: 62px;
    height: 62px;
    border-radius: 50%;
    background: #fff;
    font-size: 14px;
  }
  .wx-gauge-caption {
    color: var(--wx-color-muted, #5c6370);
  }
</style>

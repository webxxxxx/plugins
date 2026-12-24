<script lang="ts">
  import type { TranscriptProcessView } from "./conversation/transcript-data";

  let { processView }: { processView: TranscriptProcessView } = $props();
</script>

<details class="wx-process">
  <summary class="wx-process-summary">
    <span class="wx-process-chevron" aria-hidden="true"></span>
    <span class="wx-process-title">{processView.title}</span>
    {#if processView.summary !== ""}
      <span class="wx-process-latest">{processView.summary}</span>
    {/if}
  </summary>
  <div class="wx-process-body">
    {#if processView.reasoning !== undefined}
      <div class="wx-process-reasoning">{processView.reasoning}</div>
    {/if}
    {#each processView.steps ?? [] as step, index (`${step.label}-${index}`)}
      <details class="wx-process-step">
        <summary>
          <svg class="wx-process-step-icon" viewBox="0 0 24 24" aria-hidden="true">
            <path d="M14.7 6.3a4 4 0 0 0-5.4 5.4L3 18l3 3 6.3-6.3a4 4 0 0 0 5.4-5.4l-2.4 2.4-2.1-2.1 2.5-3.3Z" />
          </svg>
          <span>{step.label}</span>
        </summary>
        {#if step.arguments !== ""}
          <div class="wx-process-step-field">
            <span class="wx-process-step-label">输入</span>
            <pre class="wx-process-step-args">{step.arguments}</pre>
          </div>
        {/if}
        {#if step.output !== undefined && step.output !== ""}
          <div class="wx-process-step-field">
            <span class="wx-process-step-label">输出</span>
            <pre class="wx-process-step-args">{step.output}</pre>
          </div>
        {/if}
      </details>
    {/each}
  </div>
</details>

<style>
  .wx-process { margin: 0 0 10px; padding: 8px 12px; border: 1px solid #e5e7eb; border-radius: 10px; background: #fafbfc; color: #4b5563; font-size: 12px; }
  .wx-process-summary { display: flex; align-items: center; gap: 8px; cursor: pointer; list-style: none; color: #6b7280; }
  .wx-process-summary::-webkit-details-marker { display: none; }
  .wx-process-chevron::before { content: "▸"; display: inline-block; width: 10px; color: #9aa3b2; font-size: 10px; }
  .wx-process[open] .wx-process-chevron::before { content: "▾"; }
  .wx-process-title { color: #374151; font-weight: 600; }
  .wx-process-latest { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: #8a909a; font-size: 11px; }
  .wx-process-body { display: flex; flex-direction: column; gap: 8px; margin-top: 8px; padding-top: 8px; border-top: 1px solid #e8ecf2; }
  .wx-process-reasoning { white-space: pre-wrap; line-height: 1.55; color: #6b7280; }
  .wx-process-step { min-width: 0; }
  .wx-process-step > summary { display: flex; align-items: center; gap: 6px; cursor: pointer; list-style: none; color: #6b7280; }
  .wx-process-step > summary::-webkit-details-marker { display: none; }
  .wx-process-step > summary::before { content: "›"; width: 8px; color: #9aa3b2; }
  .wx-process-step[open] > summary::before { content: "⌄"; }
  .wx-process-step-icon { width: 13px; height: 13px; flex: 0 0 auto; color: #8b93a1; fill: none; stroke: currentColor; stroke-width: 1.8; stroke-linecap: round; stroke-linejoin: round; }
  .wx-process-step-field { display: flex; flex-direction: column; gap: 4px; margin: 6px 0 0 20px; }
  .wx-process-step-label { color: #8a909a; font-size: 11px; }
  .wx-process-step-args { margin: 0; padding: 8px; overflow: auto; border: 1px solid #e5e7eb; border-radius: 8px; background: #ffffff; color: #6b7280; font-family: var(--wx-font-mono); font-size: 11px; line-height: 1.5; white-space: pre-wrap; overflow-wrap: anywhere; }
</style>

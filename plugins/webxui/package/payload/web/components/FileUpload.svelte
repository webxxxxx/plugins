<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  interface FileMeta {
    readonly name: string;
    readonly size: number;
    readonly type: string;
  }

  let {
    label = "上传文件",
    hint = "",
    accept = "",
    multiple = false,
    maxSize = 0,
    disabled = false,
    actions,
    style,
    width,
    height,
    minWidth,
    minHeight,
    maxWidth,
    maxHeight,
    grow,
    shrink,
    basis,
    alignSelf,
    order,
    widthPercent,
    heightPercent,
    a11y,
    ...rest
  }: {
    label?: string;
    hint?: string;
    /** 原生 accept 语法：`.png,image/*,application/pdf`。 */
    accept?: string;
    multiple?: boolean;
    /** 单文件上限（字节）；0 表示不限制。 */
    maxSize?: number;
    disabled?: boolean;
    actions?: Record<string, (context?: Record<string, unknown>) => void>;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  let rootElement = $state<HTMLDivElement>();
  let inputElement = $state<HTMLInputElement>();
  let files = $state<FileMeta[]>([]);
  let errorText = $state("");

  function metaOf(file: File): FileMeta {
    return { name: file.name, size: file.size, type: file.type };
  }

  function allowed(file: File): boolean {
    if (accept.trim() === "") return true;
    const type = file.type;
    const name = file.name.toLowerCase();
    return accept
      .split(",")
      .map((entry) => entry.trim().toLowerCase())
      .filter((entry) => entry !== "")
      .some((entry) =>
        entry.startsWith(".")
          ? name.endsWith(entry)
          : entry.endsWith("/*")
            ? type.startsWith(entry.slice(0, -1))
            : type === entry,
      );
  }

  function handleFiles(incoming: File[]): void {
    if (disabled) return;
    const accepted: File[] = [];
    let rejection: string | null = null;
    for (const file of incoming) {
      if (!allowed(file)) {
        actions?.reject?.({ reason: "type", file: metaOf(file) });
        rejection ??= `不支持的文件类型：${file.name}`;
        continue;
      }
      if (maxSize > 0 && file.size > maxSize) {
        actions?.reject?.({ reason: "size", file: metaOf(file) });
        rejection ??= `文件超过 ${maxSize} 字节：${file.name}`;
        continue;
      }
      accepted.push(file);
    }
    if (accepted.length > 0) {
      const next = multiple ? [...files, ...accepted.map(metaOf)] : accepted.map(metaOf).slice(-1);
      files = next;
      const payload = multiple ? accepted.map(metaOf) : accepted.map(metaOf).slice(-1);
      actions?.select?.({ files: payload, count: payload.length });
      // A2UI payload 只放元数据；真实 File 走 DOM 事件桥，宿主据此上传。
      rootElement?.dispatchEvent(
        new CustomEvent("webxui:file-select", {
          bubbles: true,
          detail: { files: multiple ? accepted : accepted.slice(-1) },
        }),
      );
    }
    // 有拒绝项时保留错误提示；只有全部成功才清空。
    errorText = rejection ?? (accepted.length > 0 ? "" : errorText);
  }

  function resetInput(): void {
    if (inputElement !== undefined) inputElement.value = "";
  }

  function removeAt(index: number): void {
    files = files.filter((_, current) => current !== index);
    if (files.length === 0) errorText = "";
  }

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<div {...rest} bind:this={rootElement} class="wx-upload" style={inlineStyle} {...accessibilityAttributes(a11y)}>
  <div class="wx-upload-label">{label}</div>
  <div
    class="wx-upload-zone"
    class:is-disabled={disabled}
    role="button"
    tabindex={disabled ? -1 : 0}
    aria-disabled={disabled}
    data-upload-zone
    onclick={() => {
      if (!disabled) inputElement?.click();
    }}
    onkeydown={(event) => {
      if (disabled || (event.key !== "Enter" && event.key !== " ")) return;
      event.preventDefault();
      inputElement?.click();
    }}
    ondragover={(event) => {
      if (disabled) return;
      event.preventDefault();
    }}
    ondrop={(event) => {
      if (disabled) return;
      event.preventDefault();
      const dropped = event.dataTransfer?.files;
      if (dropped !== undefined && dropped.length > 0) handleFiles([...dropped]);
    }}
  >
    <input
      bind:this={inputElement}
      class="wx-upload-input"
      type="file"
      {accept}
      {multiple}
      {disabled}
      data-upload-input
      onchange={(event) => {
        const selected = event.currentTarget.files;
        if (selected !== null && selected.length > 0) handleFiles([...selected]);
        resetInput();
      }}
    />
    <span class="wx-upload-action">{disabled ? "已禁用" : "点击选择，或拖拽文件到这里"}</span>
  </div>

  {#if hint !== ""}
    <p class="wx-upload-hint">{hint}</p>
  {/if}
  {#if errorText !== ""}
    <p class="wx-upload-error" role="alert">{errorText}</p>
  {/if}

  {#if files.length > 0}
    <ul class="wx-upload-list">
      {#each files as file, index (file.name + file.size + index)}
        <li>
          <span class="wx-upload-name">{file.name}</span>
          <span class="wx-upload-size">{Math.max(1, Math.round(file.size / 1024))} KB</span>
          <button
            type="button"
            class="wx-upload-remove"
            aria-label={`移除 ${file.name}`}
            onclick={() => removeAt(index)}
          >×</button>
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .wx-upload {
    display: flex;
    flex-direction: column;
    gap: var(--wx-space-1);
    min-width: 0;
  }

  .wx-upload-label {
    color: var(--wx-color-text);
    font-size: var(--wx-font-size-sm);
    font-weight: 600;
  }

  .wx-upload-zone {
    display: flex;
    align-items: center;
    justify-content: center;
    min-height: 96px;
    padding: var(--wx-space-3);
    border: 1px dashed var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface-2);
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-sm);
    cursor: pointer;
  }

  .wx-upload-zone:focus-visible {
    outline: 2px solid var(--wx-color-primary);
    outline-offset: 2px;
  }

  .wx-upload-zone.is-disabled {
    opacity: 0.55;
    cursor: not-allowed;
  }

  .wx-upload-input {
    position: absolute;
    width: 1px;
    height: 1px;
    margin: -1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
    border: 0;
  }

  .wx-upload-hint,
  .wx-upload-error {
    margin: 0;
    font-size: var(--wx-font-size-xs);
  }

  .wx-upload-hint {
    color: var(--wx-color-muted);
  }

  .wx-upload-error {
    color: var(--wx-color-danger-text);
  }

  .wx-upload-list {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .wx-upload-list li {
    display: flex;
    align-items: center;
    gap: var(--wx-space-2);
    padding: var(--wx-space-1) 0;
    font-size: var(--wx-font-size-sm);
  }

  .wx-upload-name {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .wx-upload-size {
    flex: none;
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-xs);
  }

  .wx-upload-remove {
    flex: none;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: var(--wx-radius-1);
    background: transparent;
    color: var(--wx-color-muted);
    cursor: pointer;
  }
</style>

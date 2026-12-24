<script module lang="ts">
  let nextComposerInstance = 0;
</script>

<script lang="ts">
  import { tick, untrack, type Snippet } from "svelte";
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import {
    applyCompletion,
    completionProviders,
    type CompletionCandidate,
    type CompletionSession,
  } from "./conversation/completion";
  import {
    readFileBase64,
    validateAttachment,
    type AttachmentItem,
    type StagedAttachmentItem,
  } from "./conversation/attachments";
  import ComposerAttachments from "./conversation/ComposerAttachments.svelte";
  import ComposerCompletions from "./conversation/ComposerCompletions.svelte";
  import { getCompletionProvidersService } from "./conversation/services";
  import { handleComposerKeydown } from "./conversation/composer-keyboard";

  interface ComposerActions {
    send?: (payload: Record<string, unknown>) => void;
    stop?: (payload: Record<string, unknown>) => void;
    attach?: (payload: Record<string, unknown>) => void;
    attachError?: (payload: Record<string, unknown>) => void;
    removeAttachment?: (payload: Record<string, unknown>) => void;
    cancelUpload?: (payload: Record<string, unknown>) => void;
    retryUpload?: (payload: Record<string, unknown>) => void;
    quote?: (payload: Record<string, unknown>) => void;
    change?: (payload: Record<string, unknown>) => void;
    complete?: (payload: Record<string, unknown>) => void;
    steerAll?: (payload?: Record<string, unknown>) => void;
  }

  let {
    value = "",
    running = false,
    disabled = false,
    readonly = false,
    placeholder = "输入消息…",
    ariaLabel = "消息输入",
    minHeight = 44,
    maxHeight = 200,
    attachments = [],
    accept = "",
    maxAttachmentSize = 0,
    allowQueue = false,
    queuedCount = 0,
    hasPendingSelections = false,
    leading,
    trailing,
    hasLeadingSlot = leading !== undefined,
    hasTrailingSlot = trailing !== undefined,
    actions = {},
    style,
    width,
    height,
    minWidth,
    maxWidth,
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
    value?: string;
    running?: boolean;
    disabled?: boolean;
    readonly?: boolean;
    placeholder?: string;
    ariaLabel?: string;
    minHeight?: number;
    maxHeight?: number;
    attachments?: unknown;
    accept?: string;
    maxAttachmentSize?: number;
    allowQueue?: boolean;
    queuedCount?: number;
    hasPendingSelections?: boolean;
    leading?: Snippet;
    trailing?: Snippet;
    hasLeadingSlot?: boolean;
    hasTrailingSlot?: boolean;
    actions?: ComposerActions;
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  let draft = $state(untrack(() => value));
  let lastValue = untrack(() => value);
  let caret = $state(untrack(() => value.length));
  let composing = $state(false);
  let dragging = $state(false);
  let selectedText = $state("");
  let selectionStart = $state(0);
  let selectionEnd = $state(0);
  let staged = $state<StagedAttachmentItem[]>([]);
  let attachmentError = $state("");
  let dismissed = $state(false);
  let activeIndex = $state(0);
  let rootEl: HTMLDivElement | undefined = $state();
  let textarea: HTMLTextAreaElement | undefined = $state();
  let fileInput: HTMLInputElement | undefined = $state();
  let counter = 0;
  const instanceId = ++nextComposerInstance;
  const listboxId = `wx-composer-listbox-${instanceId}`;
  const optionId = (index: number): string => `wx-composer-option-${instanceId}-${index}`;
  const files = new Map<string, File>();
  const aborters = new Map<string, AbortController>();
  const completionService = getCompletionProvidersService();
  const completionRegistry = completionService ?? completionProviders;
  let completionRevision = $state(0);

  $effect(() => {
    if (completionService === undefined) return;
    return completionService.subscribe(() => {
      completionRevision += 1;
    });
  });

  const session = $derived.by(() => {
    completionRevision;
    return completionRegistry.find(draft, caret);
  });
  const visibleSession = $derived(dismissed ? undefined : session);
  const controllerAttachments = $derived(
    Array.isArray(attachments) ? (attachments as AttachmentItem[]) : [],
  );

  $effect(() => {
    if (value !== lastValue) {
      lastValue = value;
      draft = value;
      caret = value.length;
    }
  });
  $effect(() => {
    if (session !== undefined) activeIndex = 0;
  });
  $effect(() => {
    draft;
    resize();
  });
  $effect(() => {
    const element = rootEl;
    if (element === undefined) return;
    if (typeof ResizeObserver === "undefined") { resize(); return; }
    let lastWidth = element.clientWidth;
    const observer = new ResizeObserver(() => {
      if (element.clientWidth === lastWidth) return;
      lastWidth = element.clientWidth;
      resize();
    });
    observer.observe(element);
    return () => observer.disconnect();
  });
  $effect(() => {
    const onPointerDown = (event: PointerEvent): void => {
      if (rootEl !== undefined && event.target instanceof Node && !rootEl.contains(event.target)) {
        dismissed = true;
      }
    };
    window.addEventListener("pointerdown", onPointerDown);
    return () => window.removeEventListener("pointerdown", onPointerDown);
  });
  $effect(() => {
    return () => {
      for (const abort of aborters.values()) abort.abort();
      aborters.clear();
      files.clear();
    };
  });

  function resize(): void {
    if (textarea === undefined) return;
    textarea.style.height = "auto";
    const height = Math.min(maxHeight, Math.max(minHeight, textarea.scrollHeight || minHeight));
    textarea.style.height = `${height}px`;
  }

  function updateDraft(next: string): void {
    draft = next;
    actions.change?.({ text: next });
  }

  function handleInput(event: Event): void {
    const target = event.currentTarget as HTMLTextAreaElement;
    updateDraft(target.value);
    caret = target.selectionStart;
    dismissed = false;
    resize();
  }

  function handleSelect(): void {
    if (textarea === undefined) return;
    caret = textarea.selectionStart;
    selectionStart = textarea.selectionStart;
    selectionEnd = textarea.selectionEnd;
    selectedText = selectionEnd > selectionStart ? draft.slice(selectionStart, selectionEnd) : "";
  }

  function submit(): void {
    if (disabled || readonly || (running && !allowQueue)) return;
    if (staged.some((item) => item.status === "reading")) return;
    const canSubmitSelection = hasPendingSelections && !running;
    if (draft.trim() === "" && staged.length === 0 && !canSubmitSelection) return;
    const ready = staged
      .filter((item) => item.status === "staged")
      .map(({ id, name, size, type, dataBase64 }) => ({ id, name, size, type, dataBase64 }));
    actions.send?.({ text: draft.trim(), attachments: ready });
    for (const abort of aborters.values()) abort.abort();
    aborters.clear();
    files.clear();
    draft = "";
    caret = 0;
    selectedText = "";
    staged = [];
    attachmentError = "";
    dismissed = false;
    actions.change?.({ text: "" });
    void tick().then(() => {
      resize();
      textarea?.focus();
    });
  }

  function choose(candidate: CompletionCandidate | undefined, active: CompletionSession | undefined): void {
    if (candidate === undefined || active === undefined) return;
    const result = applyCompletion(draft, caret, active, candidate);
    draft = result.text;
    caret = result.caret;
    dismissed = false;
    actions.complete?.({
      providerId: active.providerId,
      candidateId: candidate.id,
      value: candidate.insert,
    });
    actions.change?.({ text: draft });
    void tick().then(() => {
      textarea?.focus();
      textarea?.setSelectionRange(caret, caret);
      resize();
    });
  }

  function handleKeydown(event: KeyboardEvent): void {
    handleComposerKeydown({
      event,
      disabled,
      readonly,
      composing,
      menu: visibleSession,
      activeIndex,
      running,
      allowQueue,
      queuedCount,
      setActiveIndex: (index) => (activeIndex = index),
      dismissCompletion: () => (dismissed = true),
      choose,
      submit,
      steerAll: () => actions.steerAll?.({}),
      stop: () => actions.stop?.({}),
    });
  }

  function handleFiles(input: FileList | readonly File[] | null | undefined): void {
    if (input === null || input === undefined || disabled || readonly) return;
    attachmentError = "";
    for (const file of Array.from(input)) {
      const error = validateAttachment(file, { accept, maxSize: maxAttachmentSize });
      if (error !== undefined) {
        attachmentError = error;
        actions.attachError?.({ file: file.name, error });
        continue;
      }
      const id = `att-${++counter}`;
      const abort = new AbortController();
      aborters.set(id, abort);
      files.set(id, file);
      staged = [...staged, { id, name: file.name, size: file.size, type: file.type, status: "reading" }];
      void processFile(id, file, abort);
    }
  }

  async function processFile(id: string, file: File, abort: AbortController): Promise<void> {
    try {
      const dataBase64 = await readFileBase64(file, abort.signal);
      if (abort.signal.aborted) return;
      staged = staged.map((item) =>
        item.id === id ? { ...item, status: "staged", dataBase64, error: undefined } : item,
      );
      actions.attach?.({
        id,
        name: file.name,
        size: file.size,
        type: file.type,
        dataBase64,
      });
    } catch (error) {
      if (abort.signal.aborted) return;
      const message = error instanceof Error ? error.message : String(error);
      staged = staged.map((item) =>
        item.id === id ? { ...item, status: "error", error: message } : item,
      );
      actions.attachError?.({ id, file: file.name, error: message });
    } finally {
      aborters.delete(id);
    }
  }

  function removeStaged(id: string): void {
    aborters.get(id)?.abort();
    aborters.delete(id);
    files.delete(id);
    staged = staged.filter((item) => item.id !== id);
    actions.removeAttachment?.({ id, local: true });
  }

  function retryStaged(id: string): void {
    const file = files.get(id);
    if (file === undefined || disabled || readonly) return;
    const abort = new AbortController();
    aborters.set(id, abort);
    staged = staged.map((item) =>
      item.id === id ? { ...item, status: "reading", error: undefined } : item,
    );
    void processFile(id, file, abort);
  }

  function handlePaste(event: ClipboardEvent): void {
    const pasted = event.clipboardData?.files;
    if (pasted !== undefined && pasted.length > 0) {
      event.preventDefault();
      handleFiles(pasted);
    }
  }

  function handleDrop(event: DragEvent): void {
    event.preventDefault();
    dragging = false;
    handleFiles(event.dataTransfer?.files);
  }

  function openFilePicker(): void {
    if (!disabled && !readonly) fileInput?.click();
  }

  const hasSendable = $derived(
    !disabled &&
      !readonly &&
      !staged.some((item) => item.status === "reading") &&
      (draft.trim() !== "" || staged.length > 0 || (hasPendingSelections && !running)),
  );
  const canSend = $derived(hasSendable && !running);
  const canQueue = $derived(
    hasSendable && running && allowQueue && (draft.trim() !== "" || staged.length > 0),
  );
  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, maxWidth }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<div
  {...rest}
  {...accessibilityAttributes(a11y)}
  class="wx-composer"
  class:is-dragging={dragging}
  class:is-disabled={disabled}
  data-composer
  role="group"
  aria-label="消息输入区"
  style={inlineStyle}
  bind:this={rootEl}
  ondragover={(event) => {
    event.preventDefault();
    if (!disabled && !readonly) dragging = true;
  }}
  ondragleave={() => (dragging = false)}
  ondrop={handleDrop}
>
  <ComposerAttachments
    {controllerAttachments}
    {staged}
    {attachmentError}
    onRemoveStaged={removeStaged}
    onRetryStaged={retryStaged}
    onRemoveController={(id) => actions.removeAttachment?.({ id })}
    onCancelUpload={(id) => actions.cancelUpload?.({ id })}
    onRetryUpload={(id) => actions.retryUpload?.({ id })}
  />
  {#if visibleSession !== undefined}
    <ComposerCompletions
      session={visibleSession}
      {activeIndex}
      {listboxId}
      optionId={optionId}
      onChoose={(candidate) => choose(candidate, visibleSession)}
    />
  {/if}
  {#if selectedText.trim() !== ""}
    <button
      type="button"
      class="wx-composer-quote"
      onclick={() => {
        actions.quote?.({ text: selectedText, start: selectionStart, end: selectionEnd });
        selectedText = "";
      }}
    >引用选区</button>
  {/if}
  <div class="wx-composer-row">
    <button type="button" class="wx-composer-attach" onclick={openFilePicker} disabled={disabled || readonly} aria-label="添加附件">＋</button>
    {#if hasLeadingSlot && leading !== undefined}
      <span class="wx-composer-slot" data-composer-slot="leading">{@render leading()}</span>
    {/if}
    <input
      bind:this={fileInput}
      type="file"
      multiple
      accept={accept === "" ? undefined : accept}
      hidden
      onchange={(event) => {
        handleFiles((event.currentTarget as HTMLInputElement).files);
        (event.currentTarget as HTMLInputElement).value = "";
      }}
    />
    <textarea
      bind:this={textarea}
      value={draft}
      rows="1"
      placeholder={placeholder}
      aria-label={ariaLabel}
      aria-controls={visibleSession === undefined ? undefined : listboxId}
      aria-activedescendant={visibleSession === undefined ? undefined : optionId(activeIndex)}
      disabled={disabled}
      readonly={readonly}
      oninput={handleInput}
      onkeydown={handleKeydown}
      oncompositionstart={() => (composing = true)}
      oncompositionend={() => (composing = false)}
      onselect={handleSelect}
      onpaste={handlePaste}
      onkeyup={handleSelect}
      onclick={handleSelect}
    ></textarea>
    {#if hasTrailingSlot && trailing !== undefined}
      <span class="wx-composer-slot" data-composer-slot="trailing">{@render trailing()}</span>
    {/if}
    {#if running}
      <button type="button" class="wx-composer-stop" onclick={() => actions.stop?.({})} disabled={disabled} aria-label="停止生成">停止</button>
    {/if}
    {#if !running || allowQueue}
      <button
        type="button"
        class="wx-composer-send"
        onclick={submit}
        disabled={running ? !canQueue : !canSend}
        aria-label={running ? "加入队列" : "发送消息"}
      >{running ? "排队" : "发送"}</button>
    {/if}
  </div>
  {#if running}
    <div class="wx-composer-status" role="status">{allowQueue ? "正在运行，输入会进入待发送队列" : "正在运行，可按 Esc 停止"}</div>
  {/if}
</div>

<style>
  .wx-composer { position: relative; display: flex; flex-direction: column; gap: var(--wx-space-2); padding: var(--wx-space-2); border: 1px solid var(--wx-color-border); border-radius: var(--wx-radius-2); background: var(--wx-color-surface); }
  .wx-composer.is-dragging { border-color: var(--wx-color-primary); }
  .wx-composer-row { display: flex; align-items: flex-end; gap: var(--wx-space-2); }
  .wx-composer-slot { display: flex; align-items: center; flex: none; }
  textarea { flex: 1; min-width: 0; resize: none; border: 0; outline: 0; font: inherit; line-height: 1.4; background: transparent; color: inherit; }
  button { border: 0; border-radius: var(--wx-radius-1); cursor: pointer; font: inherit; }
  button:disabled { opacity: var(--wx-disabled-opacity); cursor: not-allowed; }
  .wx-composer-attach { background: transparent; color: var(--wx-color-primary); font-size: var(--wx-font-size-lg); }
  .wx-composer-send { padding: var(--wx-space-1) var(--wx-space-2); background: var(--wx-color-primary); color: var(--wx-color-primary-contrast); }
  .wx-composer-stop { padding: var(--wx-space-1) var(--wx-space-2); background: var(--wx-color-danger); color: var(--wx-color-danger-contrast); }
  .wx-composer-status { font-size: var(--wx-font-size-xs); color: var(--wx-color-muted); }
  .wx-composer-quote { align-self: flex-start; background: transparent; color: var(--wx-color-primary); }
  @media (max-width: 480px) {
    .wx-composer { padding: var(--wx-space-1); }
    .wx-composer-send, .wx-composer-stop { padding: var(--wx-space-1) var(--wx-space-2); }
  }
</style>

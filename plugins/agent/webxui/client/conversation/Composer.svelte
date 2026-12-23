<script module lang="ts">
  let nextComposerInstance = 0;
</script>

<script lang="ts">
  import { onDestroy, onMount, tick, untrack } from "svelte";
  import {
    applyCompletion,
    completionProviders,
    type CompletionCandidate,
    type CompletionSession,
  } from "./completion";
  import {
    readFileBase64,
    validateAttachment,
    type AttachmentItem,
    type StagedAttachmentItem,
  } from "./attachments";
  import ComposerAttachments from "./ComposerAttachments.svelte";
  import ComposerCompletions from "./ComposerCompletions.svelte";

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
    hasPendingSelections = false,
    actions = {},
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
    hasPendingSelections?: boolean;
    actions?: ComposerActions;
  } = $props();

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

  const session = $derived(completionProviders.find(draft, caret));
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

  onMount(() => {
    const onPointerDown = (event: PointerEvent): void => {
      if (rootEl !== undefined && event.target instanceof Node && !rootEl.contains(event.target)) {
        dismissed = true;
      }
    };
    window.addEventListener("pointerdown", onPointerDown);
    return () => window.removeEventListener("pointerdown", onPointerDown);
  });
  onDestroy(() => {
    for (const abort of aborters.values()) abort.abort();
    aborters.clear();
    files.clear();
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
    if (disabled || readonly) return;
    if (composing || event.isComposing) return;
    const menu = visibleSession;
    if (menu !== undefined) {
      if (event.key === "ArrowDown") {
        event.preventDefault();
        activeIndex = (activeIndex + 1) % menu.candidates.length;
        return;
      }
      if (event.key === "ArrowUp") {
        event.preventDefault();
        activeIndex = (activeIndex - 1 + menu.candidates.length) % menu.candidates.length;
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        dismissed = true;
        return;
      }
      if ((event.key === "Enter" || event.key === "Tab") && !event.shiftKey) {
        event.preventDefault();
        choose(menu.candidates[activeIndex] ?? menu.candidates[0], menu);
        return;
      }
    }
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      if (!running || allowQueue) submit();
      return;
    }
    if (event.key === "Escape" && running) {
      event.preventDefault();
      actions.stop?.({});
    }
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
</script>

<div
  class="wx-composer"
  class:is-dragging={dragging}
  class:is-disabled={disabled}
  data-composer
  role="group"
  aria-label="消息输入区"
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
  .wx-composer { position: relative; display: flex; flex-direction: column; gap: 6px; padding: 8px; border: 1px solid var(--wx-color-border, #e5e7eb); border-radius: 10px; background: var(--wx-color-surface, #ffffff); }
  .wx-composer.is-dragging { border-color: var(--wx-color-primary, #2563eb); }
  .wx-composer-row { display: flex; align-items: flex-end; gap: 6px; }
  textarea { flex: 1; min-width: 0; resize: none; border: 0; outline: 0; font: inherit; line-height: 1.4; background: transparent; color: inherit; }
  button { border: 0; border-radius: 6px; cursor: pointer; font: inherit; }
  button:disabled { opacity: 0.45; cursor: not-allowed; }
  .wx-composer-attach { background: transparent; color: var(--wx-color-primary, #2563eb); font-size: var(--wx-font-size-lg, 18px); }
  .wx-composer-send { padding: 6px 10px; background: var(--wx-color-primary, #2563eb); color: var(--wx-color-primary-contrast, #fff); }
  .wx-composer-stop { padding: 6px 10px; background: var(--wx-color-danger, #b91c1c); color: var(--wx-color-danger-contrast, #fff); }
  .wx-composer-status { font-size: var(--wx-font-size-xs, 12px); color: var(--wx-color-muted, #64748b); }
  @media (max-width: 480px) {
    .wx-composer { padding: 6px; }
    .wx-composer-send, .wx-composer-stop { padding: 6px 8px; }
  }
</style>

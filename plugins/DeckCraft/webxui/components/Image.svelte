<script lang="ts">
  import { accessibilityAttributes } from "./accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";
  import { trapTabKey } from "./focus";

  let {
    src = "",
    alt = "",
    fit = "cover",
    preview = false,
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
    /** 图片地址；空串时渲染占位块而不是坏图。 */
    src?: string;
    alt?: string;
    /** 填充方式：cover 裁切 / contain 完整显示。 */
    fit?: "cover" | "contain";
    /** 点击放大预览；Esc/背景/关闭按钮退出。 */
    preview?: boolean;
    actions?: Record<string, () => void>;
    /** 受控样式子集；见 `src/components/component-style.ts`。 */
    style?: unknown;
    /** `@accessibility` 信封键：映射成 ARIA 属性。 */
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  let open = $state(false);
  let zoomed = $state(false);
  let lightbox: HTMLDivElement | undefined = $state();
  let closeButton: HTMLButtonElement | undefined = $state();

  $effect(() => {
    if (!open) return;
    const previous = document.activeElement;
    zoomed = false;
    closeButton?.focus();
    const onKeydown = (event: KeyboardEvent) => {
      if (event.key === "Escape") open = false;
    };
    window.addEventListener("keydown", onKeydown);
    return () => {
      window.removeEventListener("keydown", onKeydown);
      if (previous instanceof HTMLElement) previous.focus();
    };
  });

  const interactive = $derived(actions?.action !== undefined);

  function runAction(): void {
    actions?.action?.();
  }

  function activateOnKey(event: KeyboardEvent): void {
    if (event.key !== "Enter" && event.key !== " ") return;
    event.preventDefault();
    runAction();
  }
  // 在 globalThis 上装解析器时把 /f/... 前缀成预览地址；否则原样输出。
  const resolvedSrc = $derived.by(() => {
    if (
      !src.startsWith("/f/") &&
      !src.startsWith("assets/") &&
      !src.startsWith("./assets/")
    ) {
      return src;
    }
    const resolve = (globalThis as { __wxResolveAssetUrl?: (url: string) => string })
      .__wxResolveAssetUrl;
    return typeof resolve === "function" ? resolve(src) : src;
  });

  const inlineStyle = $derived(
    joinDeclarations(
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
      styleDeclarationsOf(style),
    ),
  );

  // 占位块默认 120px 高；显式给了高度时让 props 说了算。默认值用 height
  // 而不是 min-height：拖边时画布先写内联 height，内联能压过类上的 height，
  // 预览会实时跟手（min-height 会把小于 120 的拖动顶住）。
  const placeholderAutoHeight = $derived(
    height === undefined && minHeight === undefined && heightPercent === undefined,
  );
</script>

{#if src === ""}
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <div
    {...rest}
    class="wx-image wx-image-empty"
    class:is-auto-height={placeholderAutoHeight}
    role={interactive ? "button" : "img"}
    tabindex={interactive ? 0 : undefined}
    aria-label={alt === "" ? "图片" : alt}
    data-empty="true"
    style={inlineStyle}
    onclick={interactive ? runAction : undefined}
    onkeydown={interactive ? activateOnKey : undefined}
    {...accessibilityAttributes(a11y)}
  >
    <span class="wx-image-placeholder" aria-hidden="true">图片</span>
  </div>
{:else if preview}
  <button
    {...rest}
    type="button"
    class="wx-image wx-image-trigger"
    aria-label={alt === "" ? "放大图片" : `放大：${alt}`}
    style={inlineStyle}
    data-preview-trigger
    onclick={() => {
      runAction();
      open = true;
    }}
    {...accessibilityAttributes(a11y)}
  >
    <img class="wx-image" src={resolvedSrc} {alt} loading="lazy" decoding="async" data-fit={fit} />
  </button>
{:else}
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <img
    {...rest}
    class="wx-image"
    src={resolvedSrc}
    {alt}
    loading="lazy"
    decoding="async"
    style={inlineStyle}
    data-fit={fit}
    role={interactive ? "button" : undefined}
    tabindex={interactive ? 0 : undefined}
    onclick={interactive ? runAction : undefined}
    onkeydown={interactive ? activateOnKey : undefined}
    {...accessibilityAttributes(a11y)}
  />
{/if}

{#if open}
  <div
    bind:this={lightbox}
    class="wx-image-lightbox"
    role="dialog"
    aria-modal="true"
    tabindex="-1"
    aria-label={alt || "图片预览"}
    data-image-lightbox
    onclick={(event) => {
      if (event.target === event.currentTarget) open = false;
    }}
    onkeydown={(event) => {
      if (lightbox !== undefined) trapTabKey(event, lightbox);
    }}
  >
    <button
      bind:this={closeButton}
      type="button"
      class="wx-image-close"
      aria-label="关闭预览"
      onclick={() => (open = false)}
    >×</button>
    <button
      type="button"
      class="wx-image-zoom"
      aria-label={zoomed ? "还原图片" : "放大图片"}
      onclick={() => (zoomed = !zoomed)}
    >
      <img class="wx-image-full" class:is-zoomed={zoomed} src={resolvedSrc} {alt} data-fit={fit} />
    </button>
  </div>
{/if}

<style>
  .wx-image {
    display: block;
    max-width: 100%;
    height: auto;
    border-radius: var(--wx-radius-2);
    object-fit: cover;
  }

  .wx-image[data-fit="contain"] {
    object-fit: contain;
  }

  .wx-image[role="button"] {
    cursor: pointer;
  }

  .wx-image-trigger {
    padding: 0;
    border: 0;
    background: transparent;
    cursor: zoom-in;
  }

  .wx-image-trigger:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 2px;
  }

  .wx-image-empty {
    display: flex;
    align-items: center;
    justify-content: center;
    border: 1px dashed var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-sm);
  }

  .wx-image-empty.is-auto-height {
    height: 120px;
  }

  .wx-image-lightbox {
    position: fixed;
    z-index: 80;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: var(--wx-space-6);
    background: rgba(15, 23, 42, 0.78);
  }

  .wx-image-zoom {
    padding: 0;
    border: 0;
    background: transparent;
    cursor: zoom-in;
  }

  .wx-image-zoom:focus-visible {
    outline: 2px solid var(--wx-color-focus-ring);
    outline-offset: 4px;
  }

  .wx-image-full {
    max-width: 92vw;
    max-height: 88vh;
    object-fit: contain;
    transition: transform var(--wx-motion-fast) var(--wx-motion-ease);
  }

  .wx-image-full.is-zoomed {
    transform: scale(1.5);
    cursor: zoom-out;
  }

  .wx-image-close {
    position: absolute;
    top: var(--wx-space-3);
    right: var(--wx-space-3);
    width: 32px;
    height: 32px;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: rgba(255, 255, 255, 0.15);
    color: #fff;
    font-size: 20px;
    line-height: 1;
    cursor: pointer;
  }
</style>

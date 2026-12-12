<script lang="ts">
  import { accessibilityAttributes } from "../a2ui/accessibility";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    src = "",
    alt = "",
    fallback = "",
    size = "md",
    shape = "circle",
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
    /** 图片地址；空串直接走回退。 */
    src?: string;
    /** 读屏名；也用于生成回退首字母。 */
    alt?: string;
    /** 回退文字；优先于 alt。 */
    fallback?: string;
    size?: "sm" | "md" | "lg";
    shape?: "circle" | "square";
    style?: unknown;
    a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  let failed = $state(false);

  // 换 src 时重新尝试加载。
  $effect(() => {
    src;
    failed = false;
  });

  const label = $derived(alt !== "" ? alt : fallback !== "" ? fallback : "头像");
  const fallbackText = $derived(fallback !== "" ? fallback : initialsOf(alt));

  function initialsOf(input: string): string {
    const parts = input.trim().split(/\s+/).filter(Boolean);
    const first = parts[0]?.[0] ?? "";
    const second = parts.length > 1 ? (parts[1]?.[0] ?? "") : "";
    const text = `${first}${second}`.trim();
    return text === "" ? "?" : text.toUpperCase();
  }

  const showImage = $derived(src !== "" && !failed);

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
</script>

<span
  {...rest}
  class="wx-avatar"
  data-size={size}
  data-shape={shape}
  role="img"
  aria-label={label}
  style={inlineStyle}
  {...accessibilityAttributes(a11y)}
>
  {#if showImage}
    <img
      class="wx-avatar-image"
      src={src}
      alt=""
      loading="lazy"
      decoding="async"
      onerror={() => {
        failed = true;
      }}
    />
  {:else}
    <span class="wx-avatar-fallback" aria-hidden="true">{fallbackText}</span>
  {/if}
</span>

<style>
  .wx-avatar {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    width: 36px;
    height: 36px;
    overflow: hidden;
    background: var(--wx-color-surface-2);
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-sm);
    font-weight: var(--wx-font-weight-semibold);
    line-height: 1;
  }

  .wx-avatar[data-size="sm"] {
    width: 24px;
    height: 24px;
    font-size: var(--wx-font-size-xs);
  }

  .wx-avatar[data-size="lg"] {
    width: 48px;
    height: 48px;
    font-size: var(--wx-font-size-md);
  }

  .wx-avatar[data-shape="circle"] {
    border-radius: 50%;
  }

  .wx-avatar[data-shape="square"] {
    border-radius: var(--wx-radius-2);
  }

  .wx-avatar-image {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .wx-avatar-fallback {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    text-transform: uppercase;
  }
</style>

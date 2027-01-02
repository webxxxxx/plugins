<script lang="ts">
  import { onMount } from "svelte";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { styleDeclarationsOf } from "./style";

  let {
    storageKey = "webxui.ui",
    value = $bindable(null),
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
    ...rest
  }: {
    /** sessionStorage key；刷新保留，关标签页清除。 */
    storageKey?: string;
    /** 绑定到页面 dataModel 的临时 UI 状态。 */
    value?: unknown;
    style?: unknown;
  } & BoxProps & FlexItemProps & Record<string, unknown> = $props();

  let ready = $state(false);

  onMount(() => {
    try {
      const raw = window.sessionStorage.getItem(storageKey);
      if (raw !== null) {
        const parsed = JSON.parse(raw);
        if (parsed !== undefined) value = parsed;
      }
    } catch {
      // 临时 UI 状态读取失败时静默回退内存态。
    }
    ready = true;
  });

  $effect(() => {
    if (!ready) return;
    try {
      window.sessionStorage.setItem(storageKey, JSON.stringify(value ?? null));
    } catch {
      // 写入失败不影响页面交互。
    }
  });

  const inlineStyle = $derived(
    [
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ]
      .filter(Boolean)
      .join(";"),
  );
</script>

<span {...rest} hidden aria-hidden="true" style={inlineStyle || undefined}></span>

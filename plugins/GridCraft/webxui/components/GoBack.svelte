<script lang="ts">
  import type { Snippet } from "svelte";
  import Button from "./Button.svelte";
  import type { BoxProps, FlexItemProps } from "./layout";
  import { goBack, parseGoBackMode, type GoBackMode } from "../shared/back-navigation";

  let {
    label = "返回",
    mode = "restore",
    variant = "default",
    size = "md",
    disabled = false,
    style,
    children,
    ...rest
  }: {
    /** 按钮文字。 */
    label?: string;
    /** restore = 恢复离开前的页面状态；reload = 回到上一页并忽略保存的状态。 */
    mode?: GoBackMode | string;
    variant?: "default" | "primary" | "borderless" | "danger" | "ghost";
    size?: "sm" | "md" | "lg";
    disabled?: boolean;
    style?: unknown;
    children?: Snippet;
  } & BoxProps & FlexItemProps = $props();

  const resolvedMode = $derived(parseGoBackMode(mode));
</script>

<Button
  {...rest}
  {label}
  {variant}
  {size}
  {disabled}
  {style}
  data-goback-mode={resolvedMode}
  onclick={() => goBack(resolvedMode)}
>
  {@render children?.()}
</Button>

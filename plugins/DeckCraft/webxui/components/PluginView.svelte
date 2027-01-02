<script lang="ts">
  import { accessibilityAttributes } from "./accessibility";
  import { loadPluginUiUrl } from "./internal/platform/plugin-ui";
  import { hrefWithQuery } from "./href";
  import { boxStyleOf, flexItemStyleOf, type BoxProps, type FlexItemProps } from "./layout";
  import { joinDeclarations, styleDeclarationsOf } from "./style";

  let {
    plugin = "",
    query,
    title = "",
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
    /** 插件 id（拖入插件页签项时自动填入）。 */
    readonly plugin?: string;
    /** 加载参数（对象或查询串，可绑定数据）：自动转成 query string 合并进插件页面 URL。 */
    readonly query?: unknown;
    /** iframe 的可访问名称；缺省用“插件 <id>”。 */
    readonly title?: string;
    readonly style?: unknown;
    readonly a11y?: unknown;
  } & BoxProps & FlexItemProps = $props();

  let url = $state<string | null>(null);
  let error = $state<string | null>(null);
  let loading = $state(false);

  $effect(() => {
    const id = plugin.trim();
    let cancelled = false;
    url = null;
    error = null;
    if (id === "") {
      loading = false;
      return;
    }
    loading = true;
    void loadPluginUiUrl(id)
      .then((loaded) => {
        if (cancelled) return;
        url = loaded;
      })
      .catch((reason: unknown) => {
        if (!cancelled) error = reason instanceof Error ? reason.message : String(reason);
      })
      .finally(() => {
        if (!cancelled) loading = false;
      });
    return () => {
      cancelled = true;
    };
  });

  const inlineStyle = $derived(
    joinDeclarations(
      styleDeclarationsOf(style),
      boxStyleOf({ width, height, minWidth, minHeight, maxWidth, maxHeight }),
      flexItemStyleOf({ grow, shrink, basis, alignSelf, order, widthPercent, heightPercent }),
    ),
  );
  const frameTitle = $derived(title || (plugin.trim() === "" ? "插件页面" : `插件 ${plugin}`));
  const frameSrc = $derived(
    url === null ? null : (hrefWithQuery(url, query) ?? url),
  );
  const a11yAttributes = $derived(accessibilityAttributes(a11y));
</script>

<div
  {...rest}
  class="wx-plugin-view"
  style={inlineStyle}
  {...a11yAttributes}
  data-plugin-view={plugin}
>
  {#if error !== null}
    <p class="wx-plugin-view-error" role="alert">插件页面加载失败：{error}</p>
  {:else if url !== null}
    <iframe
      class="wx-plugin-view-frame"
      src={frameSrc ?? url}
      title={frameTitle}
      referrerpolicy="strict-origin-when-cross-origin"
    ></iframe>
  {:else if loading}
    <p class="wx-plugin-view-hint">正在加载插件页面…</p>
  {:else}
    <p class="wx-plugin-view-hint">未指定插件</p>
  {/if}
</div>

<style>
  .wx-plugin-view {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 240px;
    border: 1px solid var(--wx-color-border);
    border-radius: var(--wx-radius-2);
    background: var(--wx-color-surface);
    overflow: hidden;
  }
  .wx-plugin-view-frame {
    display: block;
    width: 100%;
    height: 100%;
    min-height: 240px;
    border: 0;
    background: var(--wx-color-surface);
  }
  .wx-plugin-view-hint,
  .wx-plugin-view-error {
    margin: auto;
    padding: var(--wx-space-3);
    color: var(--wx-color-muted);
    font-size: var(--wx-font-size-sm);
  }
  .wx-plugin-view-error {
    color: var(--wx-color-danger-text);
  }
</style>

import type { Snippet } from "svelte";

/**
 * 布局容器共享契约（Row / Column）。
 *
 * 单位一律是**设备无关像素（DIP）**：web 渲染成 CSS px，native 渲染成 dp/pt。
 * 不出现 CSS 字符串（`"12px"`、`"100%"`）——那是 web 的语法，native 端要再写一遍
 * 解析器才知道 12 和 % 是什么意思。`src/aot` 与 runtime 都只透传数字。
 *
 * 没有 `margin`：间距归容器的 `gap`（兄弟之间）与 `padding`（容器自己），
 * 这是 flex/Compose/Flutter 的公共词汇；margin 在 Compose 里根本不存在，
 * Flutter 也只能用 Padding 包一层，属于最不值得进跨端契约的一条。
 * 需要“把最后一个元素推到边上”用 `justify: "space-between"`。
 */
export interface LayoutProps {
  /** 子元素间距（DIP），映射到 flex `gap`。 */
  gap?: number;
  align?: LayoutAlign;
  justify?: LayoutJustify;
  /** flex-grow 权重；在 flex 父容器里按比例分配剩余空间。 */
  weight?: number;
  /** flex-grow（与 weight 同义，更贴近 CSS 命名）。 */
  grow?: number;
  /** flex-shrink：空间不足时是否允许压缩。 */
  shrink?: number;
  /** flex-basis（DIP）：分配剩余空间前的基准尺寸。 */
  basis?: number;
  /** 单独覆盖交叉轴对齐（覆盖父容器的 align）。 */
  alignSelf?: LayoutAlign;
  /** 排列顺序；小的在前。 */
  order?: number;
  /** 百分比宽度（0–100）；跨端都支持的相对尺寸。 */
  widthPercent?: number;
  /** 百分比高度（0–100）。 */
  heightPercent?: number;
  /** 占满可视窗口高度；用于页面根行/列或全高侧栏（`min-height:100vh`）。 */
  fillViewport?: boolean;
  /** 列间距（覆盖 gap 在水平轴上的值）。 */
  gapX?: number;
  /** 行间距（覆盖 gap 在垂直轴上的值）。 */
  gapY?: number;
  /** 四边内边距（DIP）；被 paddingX / paddingY 按轴覆盖。 */
  padding?: number;
  /** 水平内边距（DIP）。 */
  paddingX?: number;
  /** 垂直内边距（DIP）。 */
  paddingY?: number;
  width?: number;
  height?: number;
  minWidth?: number;
  minHeight?: number;
  maxWidth?: number;
  maxHeight?: number;
  /** 内容溢出策略；`auto` 就是可滚动区域。 */
  overflow?: LayoutOverflow;
  children?: Snippet;
}

export type LayoutAlign = "start" | "center" | "end" | "stretch";
export type LayoutJustify = "start" | "center" | "end" | "space-between";
export type LayoutOverflow = "visible" | "hidden" | "auto";

/**
 * 通用尺寸契约：任何组件都能声明自己的盒子尺寸（拖边改尺寸写的就是这组）。
 *
 * 和 LayoutProps 的区别：这里只有尺寸，没有 gap/padding/方向——不是容器的
 * 组件不需要那些。
 */
export interface BoxProps {
  width?: number;
  height?: number;
  minWidth?: number;
  minHeight?: number;
  maxWidth?: number;
  maxHeight?: number;
}

/**
 * flex item 契约：任何组件作为 flex 子项时都能声明自己的伸缩、顺序与百分比尺寸。
 *
 * 与 LayoutProps 的同名字段同义；容器（Row/Column/Grid）用 layoutStyleOf，
 * 叶子组件用 flexItemStyleOf，规则完全一致，只是不需要 gap/padding/方向。
 */
export interface FlexItemProps {
  /** flex-grow（与 weight 同义，更贴近 CSS 命名）。 */
  grow?: number;
  /** flex-shrink：空间不足时是否允许压缩。 */
  shrink?: number;
  /** flex-basis（DIP）：分配剩余空间前的基准尺寸。 */
  basis?: number;
  /** 单独覆盖交叉轴对齐（覆盖父容器的 align）。 */
  alignSelf?: LayoutAlign;
  /** 排列顺序；小的在前。 */
  order?: number;
  /** 百分比宽度（0–100）。 */
  widthPercent?: number;
  /** 百分比高度（0–100）。 */
  heightPercent?: number;
}

/** 尺寸 → 内联声明；dip() 已经过滤负数/NaN。 */
export interface BoxStyleOptions {
  /**
   * 容器语义：`height` 落成 `min-height`，内容变高时容器跟着长，
   * 不溢出去盖住后面的兄弟。叶组件保持固定高度。
   */
  readonly heightAsMinimum?: boolean;
}

export function boxStyleOf(input: BoxProps, options: BoxStyleOptions = {}): string {
  const declarations: string[] = [];
  pushLength(declarations, "width", input.width);
  if (options.heightAsMinimum === true) {
    const height = dip(input.height);
    const minHeight = dip(input.minHeight);
    if (height !== null || minHeight !== null) {
      pushLength(declarations, "min-height", Math.max(height ?? 0, minHeight ?? 0));
    }
  } else {
    pushLength(declarations, "height", input.height);
    pushLength(declarations, "min-height", input.minHeight);
  }
  pushLength(declarations, "min-width", input.minWidth);
  pushLength(declarations, "max-width", input.maxWidth);
  pushLength(declarations, "max-height", input.maxHeight);
  return declarations.join(";");
}

/**
 * 能接静态子组件的流式容器：`height` 是下限而不是固定高度。
 *
 * 与 `src/editor/grid.ts` 的 `isChildrenContainer` 保持同一份名单
 * （Row / Column / List / Grid）；VirtualList 是虚拟滚动视口，必须固定高度，
 * 不在名单里。响应式覆盖也按这份名单决定 height / min-height。
 */
export const FLOW_CONTAINERS: readonly string[] = ["Row", "Column", "List", "Grid"];

export function isFlowContainer(component: string): boolean {
  return FLOW_CONTAINERS.includes(component);
}

/** 参与样式折叠的字段；`wrap` 只有 Row 声明。 */
export interface LayoutStyleInput {
  gap?: number;
  align?: LayoutAlign;
  justify?: LayoutJustify;
  weight?: number;
  grow?: number;
  shrink?: number;
  basis?: number;
  alignSelf?: LayoutAlign;
  order?: number;
  widthPercent?: number;
  heightPercent?: number;
  fillViewport?: boolean;
  gapX?: number;
  gapY?: number;
  padding?: number;
  paddingX?: number;
  paddingY?: number;
  width?: number;
  height?: number;
  minWidth?: number;
  minHeight?: number;
  maxWidth?: number;
  maxHeight?: number;
  overflow?: LayoutOverflow;
  /** Row 才有：主轴放不下时换行。 */
  wrap?: boolean;
  /**
   * 容器语义：把 `height` 当最小高度（内容更高时容器跟着长），而不是硬高度。
   * Row/Column 用它避免固定高度小于子内容时子节点溢出去压到后面的兄弟节点。
   */
  heightAsMinimum?: boolean;
}

const ALIGN_ITEMS: Record<LayoutAlign, string> = {
  start: "flex-start",
  center: "center",
  end: "flex-end",
  stretch: "stretch",
};

const JUSTIFY_CONTENT: Record<LayoutJustify, string> = {
  start: "flex-start",
  center: "center",
  end: "flex-end",
  "space-between": "space-between",
};

/**
 * 把布局 props 折成一条内联样式串；纯函数，便于单测，AOT 与 runtime 共用。
 *
 * 规则：
 * - 负数和 NaN 视作“没写”，不产出声明；
 * - `paddingX` / `paddingY` 按轴覆盖 `padding`，缺省的一侧回落到 `padding`；
 * - `width/height/min/max` 直接映射 DIP 到 px，不做百分比——需要“占满”用
 *   `weight`（flex 父容器里分配剩余空间），native 端同样可映射到 Expanded。
 */
export function layoutStyleOf(input: LayoutStyleInput): string {
  const declarations: string[] = [];

  if (input.align !== undefined) declarations.push(`align-items:${ALIGN_ITEMS[input.align]}`);
  if (input.justify !== undefined) {
    declarations.push(`justify-content:${JUSTIFY_CONTENT[input.justify]}`);
  }

  const gap = dip(input.gap);
  const gapX = dip(input.gapX) ?? gap;
  const gapY = dip(input.gapY) ?? gap;
  if (gapX !== null && gapY !== null && gapX === gapY) declarations.push(`gap:${trim(gapX)}px`);
  else {
    if (gapX !== null) declarations.push(`column-gap:${trim(gapX)}px`);
    if (gapY !== null) declarations.push(`row-gap:${trim(gapY)}px`);
  }

  const all = dip(input.padding);
  const horizontal = dip(input.paddingX) ?? all;
  const vertical = dip(input.paddingY) ?? all;
  if (horizontal !== null || vertical !== null) {
    declarations.push(`padding:${trim(vertical ?? 0)}px ${trim(horizontal ?? 0)}px`);
  }

  pushLength(declarations, "width", input.width);
  const heightAsMinimum = input.heightAsMinimum === true && input.height !== undefined;
  // 容器：height 只当 min-height，内容更高时容器跟着长，不溢出去盖住兄弟。
  if (!heightAsMinimum) pushLength(declarations, "height", input.height);
  pushLength(declarations, "min-width", input.minWidth);
  if (heightAsMinimum) {
    const floor = Math.max(dip(input.height) ?? 0, dip(input.minHeight) ?? 0);
    pushLength(declarations, "min-height", floor);
  } else {
    pushLength(declarations, "min-height", input.minHeight);
  }
  if (input.fillViewport === true) declarations.push("min-height:100vh");
  pushLength(declarations, "max-width", input.maxWidth);
  pushLength(declarations, "max-height", input.maxHeight);

  const widthPercent = dip(input.widthPercent);
  if (widthPercent !== null) declarations.push(`width:${trim(Math.min(100, widthPercent))}%`);
  const heightPercent = dip(input.heightPercent);
  if (heightPercent !== null) declarations.push(`height:${trim(Math.min(100, heightPercent))}%`);

  if (input.alignSelf !== undefined) declarations.push(`align-self:${ALIGN_ITEMS[input.alignSelf]}`);
  if (input.order !== undefined && Number.isFinite(input.order)) {
    declarations.push(`order:${Math.trunc(input.order)}`);
  }
  if (input.overflow !== undefined) declarations.push(`overflow:${input.overflow}`);
  if (input.wrap === true) declarations.push("flex-wrap:wrap");

  const grow = input.grow ?? input.weight;
  if (grow !== undefined && Number.isFinite(grow)) declarations.push(`flex-grow:${trim(grow)}`);
  if (input.shrink !== undefined && Number.isFinite(input.shrink)) {
    declarations.push(`flex-shrink:${trim(input.shrink)}`);
  }
  if (input.basis !== undefined && Number.isFinite(input.basis)) {
    declarations.push(`flex-basis:${trim(input.basis)}px`);
  }

  return declarations.join(";");
}

/**
 * 把 flex item props 折成内联样式串；复用 layoutStyleOf 的同名字段规则
 * （负数/NaN 不产出声明、百分比夹到 0–100）。
 */
export function flexItemStyleOf(input: FlexItemProps): string {
  return layoutStyleOf(input);
}

function pushLength(declarations: string[], property: string, value: number | undefined): void {
  const length = dip(value);
  if (length !== null) declarations.push(`${property}:${trim(length)}px`);
}

/** 只接受有限非负数；其它值当作“未声明”。 */
function dip(value: number | undefined): number | null {
  if (value === undefined || !Number.isFinite(value) || value < 0) return null;
  return value;
}

function trim(value: number): string {
  return Number.isInteger(value) ? String(value) : String(Number(value.toFixed(3)));
}

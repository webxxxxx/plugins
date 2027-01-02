/**
 * 跨组件指针拖放的投放目标注册表（纯 TS，零 DOM 依赖）。
 *
 * DragSource 用 pointer 事件驱动拖拽（鼠标/触控/触控笔统一，不依赖 HTML5 DnD），
 * 松手时通过 dropTargetAt(clientX, clientY) 找到 Canvas 并交付 payload。Canvas 在
 * client 端用 $effect 注册/注销自己的命中区域；多个 Canvas 重叠时后注册的优先。
 */
export interface DragPoint {
  readonly clientX: number;
  readonly clientY: number;
}

export interface DropTarget {
  contains(clientX: number, clientY: number): boolean;
  /** 指针进入/离开该目标时调用，用于高亮；拖拽取消也会收到 false。 */
  over(active: boolean): void;
  drop(item: unknown, point: DragPoint): void;
}

const targets = new Set<DropTarget>();

/** 注册一个投放目标；返回注销函数（注销时清掉自身的悬停态）。 */
export function registerDropTarget(target: DropTarget): () => void {
  targets.add(target);
  return () => {
    if (targets.delete(target)) target.over(false);
  };
}

/** 取指针位置命中的最上层投放目标；没有时返回 null。 */
export function dropTargetAt(clientX: number, clientY: number): DropTarget | null {
  let found: DropTarget | null = null;
  for (const target of targets) {
    if (target.contains(clientX, clientY)) found = target;
  }
  return found;
}

/** 客户端坐标是否落在元素矩形内（零尺寸视为不可命中）。 */
export function insideClientRect(
  rect: { readonly left: number; readonly top: number; readonly width: number; readonly height: number },
  clientX: number,
  clientY: number,
): boolean {
  return (
    rect.width > 0 &&
    rect.height > 0 &&
    clientX >= rect.left &&
    clientX <= rect.left + rect.width &&
    clientY >= rect.top &&
    clientY <= rect.top + rect.height
  );
}

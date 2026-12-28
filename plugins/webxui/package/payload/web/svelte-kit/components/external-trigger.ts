/**
 * 浮层（Modal / Drawer）的外部触发器点击监听。
 *
 * triggerTarget 指向当前画布里的另一个组件：组件保持原位，点击它打开浮层。
 * 旧的内联 trigger 槽仍然渲染在原位，但设置 triggerTarget 后不再响应点击。
 * 这里按组件根元素的 data-a2ui-id（旧编辑器）或 data-wx-id（Svelte 编辑器）逐级向上匹配。
 */
function matchesTriggerTarget(node: EventTarget | null, targetId: string): boolean {
  if (!(node instanceof Element)) return false;
  let current: Element | null = node;
  while (current !== null) {
    if (
      current.getAttribute("data-a2ui-id") === targetId ||
      current.getAttribute("data-wx-id") === targetId
    ) {
      return true;
    }
    current = current.parentElement;
  }
  return false;
}

/** 监听文档上的点击；返回清理函数。调用方负责在非浏览器/设计态跳过。 */
export function bindExternalTrigger(
  targetId: string,
  open: () => void,
  isEnabled: () => boolean = () => true,
): () => void {
  const onClick = (event: Event): void => {
    if (!isEnabled()) return;
    if (!matchesTriggerTarget(event.target, targetId)) return;
    open();
  };
  document.addEventListener("click", onClick, true);
  return () => document.removeEventListener("click", onClick, true);
}

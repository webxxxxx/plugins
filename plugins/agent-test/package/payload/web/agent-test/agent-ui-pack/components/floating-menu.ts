export type FloatingMenuSide = "above" | "below";
export type FloatingMenuAlign = "start" | "end";
export type FloatingMenuOptions = {
  anchor: HTMLElement | null | undefined;
  side?: FloatingMenuSide;
  align?: FloatingMenuAlign;
  gap?: number;
  margin?: number;
  onDismiss?: () => void;
};

export function floatingMenuPosition(
  anchor: DOMRect,
  menu: { width: number; height: number },
  viewport: { width: number; height: number },
  side: FloatingMenuSide = "above",
  align: FloatingMenuAlign = "start",
  gap = 6,
  margin = 8,
): { left: number; top: number } {
  const width = Math.max(0, menu.width);
  const height = Math.max(0, menu.height);
  let left = align === "end" ? anchor.right - width : anchor.left;
  left = Math.max(margin, Math.min(left, viewport.width - width - margin));
  let top: number;
  if (side === "above") {
    top = anchor.top - height - gap >= margin ? anchor.top - height - gap : anchor.bottom + gap;
  } else {
    top = anchor.bottom + gap + height <= viewport.height - margin
      ? anchor.bottom + gap
      : anchor.top - height - gap;
  }
  top = Math.max(margin, Math.min(top, viewport.height - height - margin));
  return { left, top };
}

export function floatingMenu(node: HTMLElement, initial: FloatingMenuOptions) {
  let options = initial;
  let frame = 0;
  function place(): void {
    const anchor = options.anchor;
    if (anchor === null || anchor === undefined) return;
    const position = floatingMenuPosition(
      anchor.getBoundingClientRect(),
      { width: node.offsetWidth, height: node.offsetHeight },
      { width: window.innerWidth, height: window.innerHeight },
      options.side,
      options.align,
      options.gap,
      options.margin,
    );
    node.style.position = "fixed";
    node.style.left = `${position.left}px`;
    node.style.top = `${position.top}px`;
    node.style.bottom = "auto";
  }
  function schedule(): void {
    if (frame !== 0) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      place();
    });
  }
  const onPointerDown = (event: PointerEvent) => {
    const target = event.target;
    if (!(target instanceof Node)) return;
    if (node.contains(target) || options.anchor?.contains(target)) return;
    options.onDismiss?.();
  };
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Escape") options.onDismiss?.();
  };
  const onLayout = () => schedule();
  window.addEventListener("resize", onLayout);
  window.addEventListener("scroll", onLayout, true);
  window.addEventListener("pointerdown", onPointerDown, true);
  window.addEventListener("keydown", onKeyDown);
  let observer: ResizeObserver | undefined;
  if (typeof ResizeObserver !== "undefined") {
    observer = new ResizeObserver(() => schedule());
    observer.observe(node);
  }
  place();
  return {
    update(next: FloatingMenuOptions) {
      options = next;
      place();
    },
    destroy() {
      if (frame !== 0) cancelAnimationFrame(frame);
      window.removeEventListener("resize", onLayout);
      window.removeEventListener("scroll", onLayout, true);
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown);
      observer?.disconnect();
    },
  };
}

// 全局弹框的开合与关闭行为：项目页与交付工作台共用同一套原生 dialog 约定。
// 右上角关闭按钮用 data-dialog-close 标记；点击遮罩与 Esc 也统一走这里关闭。

export function openDialog(dialog) {
  if (!dialog) return;
  dialog.hidden = false;
  if (typeof dialog.showModal === "function") {
    if (!dialog.open) dialog.showModal();
  } else {
    dialog.setAttribute("open", "");
  }
}

export function closeDialog(dialog) {
  if (!dialog) return;
  if (typeof dialog.close === "function" && dialog.open) dialog.close();
  else dialog.removeAttribute("open");
  dialog.hidden = true;
}

export function bindDialogDismiss(root = document) {
  if (!root) return;
  root.addEventListener("click", (event) => {
    const target = event.target;
    if (!(target instanceof Element)) return;
    const closeButton = target.closest("[data-dialog-close]");
    if (closeButton) {
      const dialog = closeButton.closest("dialog");
      if (dialog) {
        event.preventDefault();
        closeDialog(dialog);
      }
      return;
    }
    // 点在遮罩上时事件目标是 dialog 本身；内容区都在子节点里。
    if (target.matches("dialog[open]")) closeDialog(target);
  });
  root.addEventListener(
    "cancel",
    (event) => {
      const dialog = event.target;
      if (!(dialog instanceof HTMLDialogElement)) return;
      event.preventDefault();
      closeDialog(dialog);
    },
    true,
  );
}

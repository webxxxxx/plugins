// 原生 dialog 的开合封装：弹框统一用 showModal，避免页面里再堆内联表单。

export function openModal(dialog) {
  if (!dialog) return;
  dialog.hidden = false;
  if (typeof dialog.showModal === "function") {
    if (!dialog.open) dialog.showModal();
  }
}

export function closeModal(dialog) {
  if (!dialog) return;
  if (typeof dialog.close === "function" && dialog.open) dialog.close();
  dialog.hidden = true;
}

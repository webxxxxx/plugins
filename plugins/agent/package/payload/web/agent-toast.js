// Agent 页面 toast 展示；调用方传入 view 与图标按钮工厂，保持 agent.js 的状态所有权。

export function showAgentToast(view, setIconButton, message, duration = 4000, { tone = '' } = {}) {
  if (view.toast?.isConnected) view.toast.remove();
  if (view.toastTimer) window.clearTimeout(view.toastTimer);
  const toast = document.createElement('div');
  toast.className = `agent-toast${tone ? ` agent-toast-${tone}` : ''}`;
  toast.setAttribute('role', tone === 'error' ? 'alert' : 'status');
  toast.title = message;
  const text = document.createElement('span');
  text.className = 'agent-toast-text';
  text.textContent = message;
  const close = setIconButton(document.createElement('button'), 'close', '关闭提示');
  close.classList.add('agent-toast-close');
  const dismiss = () => {
    if (view.toastTimer) {
      window.clearTimeout(view.toastTimer);
      view.toastTimer = null;
    }
    if (view.toast === toast) view.toast = null;
    toast.remove();
  };
  close.addEventListener('click', dismiss);
  toast.append(text, close);
  document.body.append(toast);
  view.toast = toast;
  view.toastTimer = window.setTimeout(() => {
    if (view.toast === toast) {
      view.toast = null;
      view.toastTimer = null;
    }
    toast.remove();
  }, duration);
}

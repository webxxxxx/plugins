// 工作台小型 DOM 构造助手；请求表单与待办视图共用。

export function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

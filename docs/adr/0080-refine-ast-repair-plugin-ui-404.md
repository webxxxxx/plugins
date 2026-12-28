# 0080 refine AST 错名修复与 plugin-ui 404 token 刷新

## 背景

- refine 模型返回页面源码时，`Button` 的 `text` 等错名偶发未被简单正则覆盖（属性表达式内含 `>`、跨行、`{text}` 简写等）。
- 插件重新发布/重启后，已打开的旧编辑器页面仍旧 token 路径的 RPC 返回 HTTP 404；`plugin-ui.mjs` 仅在 401 时自动申请新 token 并刷新，于是用户看到裸 `HTTP 404`，误以为是模型调用失败。

## 决策

- refine 源码修复先用保守正则，再用 Svelte AST 遍历 Component 属性，按 catalog 真实 props 改写未声明的常见错名；无法解析的源码仍走错误反馈重试。
- `plugin-ui.mjs` 的 RPC 入口（invokeResult / invoke 等）在 401 或 404 时调用 `renewTokenOnUnauthorized` 申请新 token 并刷新页面。


## 验证

- 单测覆盖表达式含 `>` 的 Button.text → label；live 编辑器单步 refine 成功生成候选；现有完整测试通过。

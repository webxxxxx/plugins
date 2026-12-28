# 0096 标准 Svelte 应用使用发布选择的入口页

## 背景与事实

- 发布对话框的 `entryPage` 会写入应用元数据 `.webxui/project.json` 的 `app.entryPage`，`publish::normalize_meta` 会验证页面存在；但标准工程模板的 `webxui/lib/router.svelte.ts` 在无 hash 时固定 `return raw || "home";`，没有消费 entryPage。
- 构建脚本 Vite 打包后由宿主打开 `package/payload/web/index.html`，应用首屏 app Svelte 通过 router 取 `pages[router.page]`，所以选择 `baidu` 安装后仍显示 `home`。
- 旧项目已存在 `router.svelte.ts`，需要可升级但不覆盖用户自定义 router。

## 决策

- 模板新增 `webxui/lib/entry-page.ts`（`ENTRY_PAGE` 常量）；`router.svelte.ts` 读取 `raw || ENTRY_PAGE || "home"`。
- `standard_project::prepare_build` 根据 `app.entryPage` 生成/更新 `webxui/lib/entry-page.ts`；`ensure_scaffold` 默认写 `home`。
- 旧项目升级：若 `router.svelte.ts` 等于旧模板内容，替换为新模板；用户修改过的 router 不覆盖（会在 entryPage 未生效时需自行读取 ENTRY_PAGE）。
- 入口页字段仍按现有元数据校验；构建产物 index 不需要额外 host 改动。

## 验证

- scaffold 生成 entry-page.ts 且新 router 引用 ENTRY_PAGE。
- prepare_build 写入 app.entryPage，旧模板 router 升级，guard 后构建结果可默认打开 baidu。
- 完整 vitest / 单元测试、插件构建安装。

# 0092 AI refine 改为增量补丁输出

## 背景与事实

- 当前 `refine-remote.ts` 系统提示要求模型返回完整 `.svelte` 页面源码；实测 `home.svelte` 14.5 KB、组件指南 13.2 KB，每次自动轮都要重新输出整页，单轮 10–20 秒；旧 A2UI/Express 只返回很小的操作 JSON，因此明显更快。
- 补丁可以直接作用于 `writeSveltePage(input.snapshot)`，再经原有 `repairRefineSource` / `parseSveltePage` / `validateRefineProposals` 校验；小程序改动无需让模型复制整页。

## 决策

- 系统提示改为优先要求返回 `SEARCH/REPLACE` 块：
  ```
  <<<<<<< SEARCH
  原样复制的当前源码片段
  =======
  修改后的片段
  >>>>>>> REPLACE
  ```
  可多个块；若必须整体重写仍允许返回完整 `.svelte` 源码作为兼容。
- 新增纯函数模块 `src/editor/refine-patch.ts`：`hasRefinePatch`、`applyRefinePatch(source, patch)`；按行精确匹配，替换首个匹配；无匹配/格式错误抛可读错误。
- `refine-remote.ts` 解析响应：有 patch 块时先应用到当前规范源码，再修复别名并解析为 PageDoc；无 patch 块走原完整源码路径。patch 应用失败时进入既有重试，并在提示中要求准确复制或改回完整源码。
- 保持现有提案、diff、校验、自动运行与 blob 截图逻辑不变。

## 验证

- 单测：patch 应用多块/顺序替换/错误匹配；provider 收到 patch 响应生成正确提案；完整源码兼容测试继续通过。
- 真实 refine 对比单轮响应耗时（目标显著下降）；完整 vitest、构建安装通过。

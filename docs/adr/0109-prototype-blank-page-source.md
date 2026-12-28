# 0109 原型设计新增页面允许空源码并生成默认页面

## 背景与事实

- 工作台原型设计「新增页面」表单的源码 textarea 默认空；`workbench-prototype.mjs::readPrototypePageForm` 对空源码抛“页面源码不能为空”，后端 `prototype_pages::save` 同样拒绝空 source。
- 标准工程页面要求 `data-wx-id="root"` 与可解析的 Svelte 5 源码；页面标题保存在页面 `dataModel.title`。
- 新建页面只填 name/title 是常见路径，不应强制用户先手写 Svelte 源码；空源码应生成可编辑、可构建的最小页面。

## 决策

- 前端 `readPrototypePageForm` 不再拒绝空源码：空时生成默认页面模板（标题来自表单 title，否则 name）。
- 后端 `prototype_pages::save` 也做同样的兜底，保证直接调用能力时行为一致；默认模板：
  - `<script lang="ts">let data = $state({ "title": "<title>" });</script>`
  - `<div data-wx-id="root" style="min-height:100vh;padding:24px;box-sizing:border-box;"></div>`
- 非空源码原样写入；编辑页面清空源码也会生成默认页面；名称规则/项目类型校验不变。

## 验证

- Rust 测试：空源码保存成功，文件包含 root 原生 div 与 title 数据；
- 前端读取表单不再抛错；插件构建安装。

# ADR-0147：简单项目源码 ZIP 导出时补齐标准构建脚手架

## 背景与事实

- ADR-0146 为修复 `读取 ...\Cargo.toml 失败`，让缺少 `Cargo.toml` 的简单项目只导出已有 `webxui/` 源码。用户随后明确指出“导出zip源码，没有打包脚本”“没有构建脚本”：该方案只解决下载报错，导出的包不可构建，不能接受。
- 旧简单项目工作区（如 `proj-fe8f063a987b`）缺少 `Cargo.toml`、`src/main.rs`、`build.sh`、`build.json`、`package/manifest.json`、`webxui/package.json`、`webxui/vite.config.ts`、`webxui/index.html`、`webxui/main.ts` 等标准脚手架；这些文件由 `standard_project::ensure_scaffold`（`src/standard_project.rs` 约 324 行）按 `app` 元数据生成，已有文件不覆盖。
- `standard_project::ensure_source_backend` 需要 `Cargo.toml` 才能迁移后端模板；当前导出链路 `project_bundle::export_source_zip` 在缺失 Cargo.toml 时跳过了它，直接收集现有源码（ADR-0146）。
- 不能直接把脚手架写回用户工作区：简单项目的现有页面/组件/资源应保持不变，用户只是导出源码包。导出可在宿主临时目录中建立工作区副本，补脚手架后收集成 ZIP，结束时清理。
- `SVCD_TEMP_DIR` 是宿主提供的临时目录（`main.rs` 的 `temp_dir()` / blob writer 已在用）；项目级临时目录可作为测试与无环境变量时的兜底。

## 决策

1. `project_bundle::export_source_zip` 保持“完整标准工程导出”的原有行为；当工作区缺少 `Cargo.toml` 时，走新的 `collect_scaffolded_source`：
   - 先把项目现有源码按原导出过滤规则读到内存（`collect_source`）。
   - 在临时目录（优先 `SVCD_TEMP_DIR`，否则系统临时目录；测试可注入项目内 `target/test-tmp`）创建唯一 staging 根，把现有文件按相对路径写入（不复制 `node_modules`、`dist`、构建产物等）。
   - 从项目 `.webxui/project.json` 的 `app`（缺失时用项目 slug/title/0.1.0）构造元数据，调用 `standard_project::ensure_scaffold` 补齐标准脚手架（`build.sh`、`build.json`、`Cargo.toml`、`src/main.rs`、`package/manifest.json`、`webxui/package.json`、`vite.config.ts`、`index.html`、`main.ts`、库入口等），再调用 `ensure_source_backend` 规范后端依赖。
   - 从 staging 重新收集文件，删除 staging 后返回 ZIP 数据；任何一步失败也会清理 staging。原工作区不被写入或覆盖。
2. ZIP 始终使用标准“可构建源码包”的使用说明；若导出时补过脚手架，在说明中注明“脚手架仅在导出临时目录生成、未写回原工作区”。
3. 测试：无 `Cargo.toml` 的简单项目导出 ZIP 必须包含 `build.sh`、`build.json`、`Cargo.toml`、`src/main.rs`、`package/manifest.json`、`webxui/package.json`、`webxui/vite.config.ts` 与说明文件，同时保留原自定义页面/资源；原工作区导出前后都不存在 `Cargo.toml`。完整标准工程导出测试继续验证原模板迁移分支。临时文件使用项目 `target/test-tmp` 并在测试内清理。
4. 更新 ADR-0146 顶部历史注记，runbook 增加记录；真实宿主验证导出的 ZIP 具备构建脚本。

## 取舍与边界

- 导出过程需要临时写入一份源码副本；副本在 `SVCD_TEMP_DIR`（或测试指定的项目目录）内生成并在成功/失败路径清理，不进入用户工作区。极大项目导出会占用相应临时空间，但受现有 64 MiB/4096 文件限制。
- 生成的是项目现有 `app` 元数据的标准脚手架；如果原项目缺组件清单/自定义组件依赖，导出包仍可继续编辑与构建，但可能需要按项目实际补齐组件依赖。用户工作区的当前内容仍是后续编辑的唯一来源。
- 不改变 `ensure_scaffold` 的“已有文件不覆盖”语义；已有 `webxui/package.json` 等文件在 staging 中保持原样，只补缺失项。
- ADR-0146 的“无 Cargo.toml 不生成脚手架、只导出源码”决策被本 ADR 取代，其余关于导出不修改原工作区的约束继续有效。

## 验证方式

- `cargo test --offline project_bundle`：新增/更新的脚手架补齐测试与完整工程导出测试通过；插件全量 Rust 测试通过。
- 真实宿主（重装后）调用 `export_source_zip({id:"proj-fe8f063a987b"})`，读取 blob ZIP，确认包含所有构建脚本、原 `webxui/pages/test.svelte` 与资源，且原工作区没有新增 `Cargo.toml`。
- 不修改 `D:\bd` 的用户改动。

## 验证结果（2026-12-30）

- Rust：`cargo test --offline project_bundle` 2 项通过（完整工程导出回归 + 无 `Cargo.toml` 简单项目导出）；新增测试断言 ZIP 含 `build.sh`/`build.json`/`Cargo.toml`/`src/main.rs`/`package/manifest.json`/`webxui/package.json`/`webxui/vite.config.ts`，保留原 `home.svelte` 内容；webxui 插件 Rust 全量 **218 passed**。
- 真实宿主（最终安装 WebXUI 0.3.211，PID 11036）：调用 `export_source_zip({id:"proj-fe8f063a987b"})` 返回 `$blob`，读取 ZIP **404,872 字节 / 270 个文件**；包含 `build.sh`、`build.json`、`Cargo.toml`、`src/main.rs`、`package/manifest.json`、`webxui/package.json`、`webxui/vite.config.ts`、`webxui/index.html`、`webxui/main.ts`、`.plugin.json`、`README.md` 与原 `webxui/pages/test.svelte`、组件资源；说明文件写明脚手架在导出临时目录补齐、不写回工作区。导出后 `C:\Users\zh\.webxui\projects\test-996e84c1\Cargo.toml` 仍不存在。
- 安装：WebXUI 0.3.211（PID 11036），编辑器主包仍为 `svelte-pXJJItyx.js`、CSS `svelte-r0MpGk7a.css`，与构建产物 SHA-256 一致；`D:\bd` 保持用户原有 `home.svelte` 改动。

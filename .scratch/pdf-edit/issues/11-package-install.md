# 11: 打包 / 安装验收（plugin-tools build + check + install）

Status: closed

**What to build:** 让 `pdf-edit` 能作为一个合法的 `.spk` 走完本地验收闭环：`plugin-tools build` → `plugin-tools check` → `plugin install`/`start` → 真实调 `inspect`/`edit` → `stop`；`package/` 无源码/构建产物。

**Blocked by:** 01（inspect 骨架）

**Status:** done（commit 095fee4）—— 一处留给用户执行（见下）

- [x] `plugin-tools build --platform x86_64-pc-windows-msvc` 成功
- [x] `plugin-tools check dist/*.spk` 退出码 0
- [ ] 本地 `plugin install` / `start` / `status` 正常 —— **未执行：属宿主生命周期操作，会动正在跑的 svcd，留给用户**
- [x] 至少调一次 `inspect` + 一次 `edit`，错误参数返回 `isError`
- [x] `package/` 干净（无源码/构建产物）

**落地**
- 仓库里的 `bin/plugin-tools` 是 **Linux ELF**，在 Windows 上跑不了。改为从 `tools/cli` 自编 Windows 版：`cargo build --release --offline` → `tools/cli/target/release/plugin-tools.exe`。（`plugin-tools build` 内部的 `cargo build --release --target …` 需要联网解析时，套 `CARGO_NET_OFFLINE=true`；未改 `build.json`。）
- `build` → `dist/pdf-edit-0.1.0-x86_64-pc-windows-msvc.spk`（约 10.6 MB，内含 `payload/bin/pdf-edit.exe`）。
- `check` → 退出码 0（`platform: x86_64-pc-windows-msvc (host match: yes)`；`signature: missing` 未签名，本地验收可接受）。
- 协议级验收（不碰正在跑的 svcd）：直接起 `target/x86_64-pc-windows-msvc/release/pdf-edit.exe`，按协议 1 走 stdio：
  - `tools/call inspect` → `editable:true`、`lines[0].bbox = [72.0, 60.0, 59.34, 12.0]`（左上原点）
  - `tools/call edit`（`find: "Hello world"` → `text: "Salut monde"`，`overwrite:true`）→ `{"edits":1,"fields":0,"images":0,"warnings":[]}`
  - `tools/call inspect` 指向不存在的文件 → **`isError: true`**，进程不崩
- `package/` 跑完只剩 `manifest.json` / `config.schema.json` / `config/config.json`；`payload/bin` 与 `dist/` 都在 `.gitignore` 里。
- `manifest.json` 给两个能力补了 `effect`：`inspect` → `"read"`，`edit` → `"write"`（与 `plugins/agent` 的宿主工具目录约定一致）。

**留给用户的命令**（在 `plugins/pdf-edit` 或仓库根下按本地习惯执行）
```
bin/plugin install dist/pdf-edit-0.1.0-x86_64-pc-windows-msvc.spk
bin/plugin start pdf-edit
bin/plugin status pdf-edit
```
（`bin/plugin` 同样是 Linux ELF；Windows 本地要么用容器里的这两个二进制，要么自己编 `tools/cli`。）

# 11: 打包 / 安装验收（plugin-tools build + check + install）

**What to build:** 让 `pdf-edit` 能作为一个合法的 `.spk` 走完本地验收闭环：`plugin-tools build` → `plugin-tools check` → `plugin install`/`start` → 真实调 `inspect`/`edit` → `stop`；`package/` 无源码/构建产物。

**Blocked by:** 01（inspect 骨架）

**Status:** ready-for-agent

- [ ] `plugin-tools build --platform x86_64-pc-windows-msvc` 成功
- [ ] `plugin-tools check dist/*.spk` 退出码 0
- [ ] 本地 `plugin install` / `start` / `status` 正常
- [ ] 至少调一次 `inspect` + 一次 `edit`，错误参数返回 `isError`
- [ ] `package/` 干净（无源码/构建产物）

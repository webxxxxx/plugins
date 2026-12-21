---
id: 14-14-adr-0002-spec-out-of-scope
title: "14: 文档 —— ADR 0002 + 同步旧 spec 的 Out of Scope 与已知缺口"
status: closed
labels: [ready-for-agent]
blocked_by: []
part_of: pdf-edit-web-ui/spec
---

# 14: 文档 —— ADR 0002 + 同步旧 spec 的 Out of Scope 与已知缺口

**What to build:** 新增 `plugins/pdf-edit/docs/adr/0002-web-ui.md`：记录推翻 ADR 0001 的「只做 tool、headerless」前提，以及渲染（`render` + 叠框）、草稿一次提交、保存与另存语义、旋转页降级这几条决定与它们的取舍。同步 `plugins/pdf-edit/docs/specs/pdf-edit.md` 的 Out of Scope（去掉「网页 UI、页面渲染预览」）与「已知缺口」（旋转页降级、重排+样式限制保留、新增图片留到下一版）。根 `GLOSSARY.md` **不动**。

**Blocked by:** 无（可立即开工）

**验收**
- [ ] ADR 0002 存在，写明「为什么推翻 0001」与 4 条决定的取舍
- [ ] 旧 spec 的 Out of Scope 与已知缺口与新结论一致，不再自相矛盾
- [ ] `GLOSSARY.md` 未被修改

见 `.scratch/pdf-edit-web-ui/spec.md`（Implementation Decisions §文档）。

## Comments

### comment 1

票 14 完成：ADR 0002 落地 + 旧 spec 与 ADR 0001 同步（commit 4315321、25c2d8a）

### comment 2

done —— commit `4315321` + 评审收口 `25c2d8a`（分支 `feat/pdf-edit-spec-v1`）。

**验收对照**
- [x] ADR 0002 存在：`plugins/pdf-edit/docs/adr/0002-web-ui.md`，写明「为什么推翻 0001」（背景里 5 条查证到的事实约束）与 4 条决定的取舍（渲染 render+叠框 / 草稿一次提交与 rebase / 保存与另存语义 / 旋转页降级），`考虑过的备选` 里 7 条被否方案（含「旋转页本轮一并归一化 / 不处理接受错位」）。
- [x] 旧 spec 的 Out of Scope 与已知缺口一致：Out of Scope 保留「坐标定位、新增表单字段、跨段流式排版、字体补齐、解密后写回」，网页 UI 与渲染预览改标「由后续规格 pdf-edit-web-ui 承载，不并入本第一版规格」；已知缺口补上「网页编辑器只做图片替换、新增图片（拖框定位）留到下一版」，旋转页与重排+样式两条也注明网页编辑器的降级/预检做法。ADR 0001 加了 3 处推翻注记（状态行、形态条、`--ui headerless` 脚手架条）。
- [x] `GLOSSARY.md` 未被修改（`git diff --name-only -- GLOSSARY.md` 为空）。

**评审收口（Standards 轴 + Spec 轴子代理）**
- Spec 轴 7 条已修：旋转页降级缺取舍（A1）、rebase 的 `read_root` 前提丢失（A2）、已知缺口漏「新增图片留到下一版」（A3）、`render` 的拒绝闸门与 `read_root`/`max_bytes` 边界未进 ADR（A4）、把未实现写成既成事实（C1/C2）、六条契约数成了「四条」（C4）、页面手段漏 `invokeResult`（C5）、「并单独立票」改为「尚未立票」（C6）、`GLOSSARY.md` 不动理由的措辞（C7）。
- Standards 轴：裸写「ADR 0002」会与根 `docs/adr/0002-packer-and-verifier-stay-one.md` 撞号 → 统一改成「pdf-edit ADR 0002」并写全 `plugins/pdf-edit/docs/adr/0002-web-ui.md`；`seam` 这一未进 glossary 的词改成「测试接缝」；6 处复述同一指针收敛成 3 处。
- **未做（留给用户决定）**：ADR 落位。`AGENTS.md` / `docs/agents/domain.md` / `skills/svcd-plugin/SKILL.md` 都写「架构决策在根 `docs/adr/`」，而 ADR 0001 已在 `plugins/pdf-edit/docs/adr/`、且本票指定同一路径 —— 沿用先例，未迁移；若要收敛，可把两份挪到根 `docs/adr/`（现用到 0008）或在 `docs/agents/domain.md` 补一句「插件内局部 ADR 允许在 `plugins/<id>/docs/adr/`」。

**未改 Rust / manifest**（纯文档票）：`ui: web` 与 `render` 能力由票 07 / 02 实现，文档里已按「尚未实现」措辞。


# WordCraft 归属与许可（随包声明）

本插件（svcd 插件 id `wordcraft`）**不含**上游 WordCraft 的源码，只分发上游
[storytold/wordcraft](https://github.com/storytold/wordcraft) `v0.22.0` 的**未修改**发布产物：

| 随包路径 | 来源 |
|---|---|
| `payload/web/` | `wordcraft-web-0.22.0.zip`（WebASM 静态站，摊平到 payload/web 根） |
| `payload/bin/wordcraft-cli(.exe)` | 平台发布包内的 `wordcraft-cli`（Windows 取自 `wordcraft-0.22.0-windows-x64-portable.zip`、Linux 取自 `wordcraft-0.22.0-linux-x86_64.tar.gz`、macOS 取自 `wordcraft-cli-0.22.0-macos-universal.zip`） |

产物的名称与 sha256 钉死在仓库根 `prebuild.json`，构建时逐个校验后落位；`size` 未钉时不校字节数。

## 上游许可

上游的完整许可与第三方材料清单随 WebASM 站一起分发在 `payload/web/` 内，与本声明一并
构成合规材料。具体许可名称与条文以 `payload/web/` 内的许可文件（`LICENSE-*` / `NOTICE` /
`ATTRIBUTION.md` 等）为准：本仓没有把上游许可再拄一份，以免与上游版本漂移。

## 商标

「WordCraft」「ArtCraft」的名称、字标与徽标属于上游作者，**不在**开源许可覆盖范围内。
本插件以「运行上游未修改产物」的方式附带引用这些名称，不暗示上游对本插件的认可或背书。

## 本插件自身

插件侧的 Rust 桥代码（`src/`）、构建与上传脚本（`build.sh`、`scripts/`）、测试与本声明由本仓
作者提供。

## 体积说明

上游产物未纳入版本库，构建时按 `prebuild.json` 从七牛 prebuild 镜像（缺失时回退到上游
GitHub release 并在日志打印回退）取回并校验，缓存于 `.cache/prebuild/`。因此 `.spk` 体积
主要由上游 WebASM 站与 `wordcraft-cli` 构成（两者合起来上百 MB），不占版本库。

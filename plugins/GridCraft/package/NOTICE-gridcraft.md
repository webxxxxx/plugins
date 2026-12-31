# GridCraft 归属与许可（随包声明）

本插件（svcd 插件 id `gridcraft`）**不含**上游 GridCraft 的源码，只分发上游
[storytold/gridcraft](https://github.com/storytold/gridcraft) `v0.20.0` 的**未修改**发布产物：

| 随包路径 | 来源 |
|---|---|
| `payload/web/` | `gridcraft-web-0.20.0.zip`（WebASM 静态站，摊平到 payload/web 根） |
| `payload/bin/gridcraft-cli(.exe)` | 平台发布包内的 `gridcraft-cli`（Windows 取自 `gridcraft-0.20.0-windows-x64-portable.zip`、Linux 取自 `gridcraft-0.20.0-linux-x86_64.tar.gz`、macOS 取自 `gridcraft-cli-0.20.0-macos-universal.zip`） |
| `payload/icons/gridcraft.png` | 上游 WebASM 站里作为 favicon 的 `.ico` 中最大的一张 PNG（256×256），构建时原样抽出，未重新绘制 |

产物的名称、sha256 与字节数钉死在仓库根 `prebuild.json`，构建时逐个校验后落位。

## 上游许可

GridCraft 以 **MIT License 或 Apache License 2.0（任选其一）** 双许可发布：

    GridCraft
    Copyright (c) 2026 ArtCraft Team and the GridCraft contributors.
    Licensed under the MIT License or the Apache License, Version 2.0, at your option.

上游的完整许可与第三方材料清单随 WebASM 站一起分发在 `payload/web/` 内，与本声明一并构成
合规材料：

- `payload/web/LICENSE-MIT`、`payload/web/LICENSE-APACHE` —— 上游 MIT 与 Apache-2.0 全文
- `payload/web/NOTICE` —— 上游 NOTICE（含捆入的第三方材料与其各自许可，字体适用
  SIL Open Font License 1.1，条文见该文件内）
- `payload/web/ATTRIBUTION.md` —— 逐文件的作者/来源/许可清单

上游 WebASM 产物本身未附带 `OFL-*.txt` 单行本，字体许可条文列在 `NOTICE` 内。

## 商标

「GridCraft」「ArtCraft」的名称、字标与徽标是 ArtCraft Team 的商标，**不在**上述开源许可
覆盖范围内（上游 `docs/brand/LICENSE-brand.txt`）。本插件以「运行上游未修改产物」的方式
附带引用这些名称；`payload/icons/gridcraft.png` 是上游产物自带的图标文件原样抽出，未做
修改或再造。本插件没有把上游徽标用作自己的商标，也不暗示上游对本插件的认可或背书。

## 本插件自身

插件侧的 Rust 桥代码（`src/`）、构建与上传脚本（`build.sh`、`scripts/`）与本声明由本仓库
作者提供。

## 体积说明

上游产物未纳入版本库，构建时按 `prebuild.json` 从七牛 prebuild 镜像（缺失时回退到上游
GitHub release 并在日志打印回退）取回并校验，缓存于 `.cache/prebuild/`。因此 `.spk` 体积
主要由上游 WebASM 站（约 39 MB wasm）与 `gridcraft-cli`（约 24–27 MB）构成，整包约 67 MB。

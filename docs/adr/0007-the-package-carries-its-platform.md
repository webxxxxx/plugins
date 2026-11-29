# 平台号跟着包走，不跟着 artifact 目录走

签名 job 要把每个分阶段包重新 `bundle` 成 `.spk`，而 `--platform` 只能由构建 job 交过来。以前它从 artifact 的目录名里抠（`pkg-<id>-<platform>[-<device>]`），因为 `download-artifact` 平时就是"一个 artifact 一个目录"。这个前提不成立：带 `pattern` 且只命中**一个** artifact 时，`actions/download-artifact@v5` 把它摊到下载根目录（`artifacts.length === 1 ? resolvedPath : ...`），于是 `pkgs/*/pkg.tgz` 一个都匹配不上。webbind v1.0.2 只发一个包，整条 release 就这样断在 `no packages were signed`。

我们选择让**包自己带平台号**：构建 job 在 `dist/stage` 里 `package/` 旁边写一个单行 `platform` 文件，和 `package/` 一起打进 `pkg.tgz`；签名 job 用 `find` 找 `pkg.tgz`（不管几层），平台号读这个文件。设备后缀仍然取包 manifest 的 `compat.devices[0]`。

## Considered Options

- **让 `download-artifact` 的布局稳定下来**：否决。摊平是 action 自己的分支，输入里没有任何开关能关掉它；能改的只有"我们假设它长什么样"。
- **把平台号编进 artifact 名，签名 job 再 `gh api` 查一遍**：否决。多一次 API 调用、job 还要 `actions: read`，而且把平台号的第二份真相继续拴在文件名上——同一条路已经漏签过一次。
- **把平台号写进 manifest**：否决。`bundle` 会规范化 manifest 并拒绝未知键，平台是打包时才盖上去的东西，不该混进插件自己的身份记录。
- **签名 job 里再留一条"目录名兜底"**：否决。兜底只在布局是旧的那种时候才走到，正好是最容易悄悄错的地方；缺 `platform` 就大声失败。

## Consequences

- 构建 job 打的 tar 从 `package` 变成 `package platform`，签名 job 的发现方式从通配符变成 `find`；两头一起由 `tools/release-sign-test.sh` 钉住（摊平 / 嵌套 / 混合、缺 `platform`、空树、缺签名钥）。
- 签名 job 因此多了 `actions/checkout`（只为那个脚本；包来自 artifact）。它本来就在跑仓库编出来的 `bin/plugin`，所以这一处不是在扩大信任面。
- `--platform` 的取值不变（仍是矩阵的 `matrix.platform`），产物名 `<id>-<version>-<platform>[-<device>].spk` 不变。
- 签名循环用 fd 3 读包列表：循环里跑的都是外部命令，谁顺手读一下 stdin 就会把后面的包吞掉。

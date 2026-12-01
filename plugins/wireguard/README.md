# wireguard — WireGuard 隧道

把旧固件里 `autostart/10-wireguard` + `sh/wg-start.sh` + `sh/wg-lan-fix.sh` 合成一个
svcd 插件。隧道、密钥、peer 和管理页面都在插件里，生命周期交给宿主。

**一个插件，三种入口，按包里的二进制和平台自动选：**

| 包 | 后端 | 接口怎么来 | 入口 |
|---|---|---|---|
| `…-aarch64-unknown-linux-musl-sr6110.spk` | 内核模块 | 包内 `wireguard.ko` + `ip link add type wireguard` | `wireguardd.sh`（sh） |
| Linux 通用包 | gotatun（用户态） | 包内 `gotatun` 建 TUN（要 `/dev/net/tun`） | `wireguardd.sh`（sh） |
| macOS（`*-apple-darwin`） | gotatun（用户态） | gotatun 建 utun（名字由内核分配） | `wireguardd.sh`（sh） |
| Windows（`x86_64-pc-windows-msvc`） | gotatun（用户态） | gotatun + wintun 适配器 | `wg-tool.exe`（Rust） |

Linux / macOS 是同一套 `wireguard.sh` / `wireguardd.sh` / 管理页面：`WG_IMPL=auto`
时包里有 `wireguard.ko` 就走内核，否则用 `gotatun`；`data/settings` 里可以强制指定。
Windows 没有 wg 工具（wireguard-tools 的 Windows 目标要 llvm-mingw + wincompat），
所以入口、UAPI 客户端、密钥、netsh 配置全在那个 Rust 程序里，它同时是 exec、
lifecycle 和五个能力钩子。

当前支持并出包的七个三元组：`x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl`、
`armv7-unknown-linux-musleabihf`、`x86_64-unknown-linux-gnu`、`aarch64-apple-darwin`、
`x86_64-apple-darwin`、`x86_64-pc-windows-msvc`，外加 `sr6110` 变体。全部从源码编：
Linux 的 `gotatun` 静态链、`wg` 静态链；macOS 的 `wg` 跟系统 libc 走；Windows 的
`gotatun` / `wg-tool` 是自足的 exe（静态 CRT），wintun.dll 内嵌在 `wg-tool.exe` 里、
首次运行释放到 `data/`。

## 产物

```
wireguard-1.2.13-x86_64-unknown-linux-musl.spk
wireguard-1.2.13-aarch64-unknown-linux-musl.spk
wireguard-1.2.13-armv7-unknown-linux-musleabihf.spk
wireguard-1.2.13-x86_64-unknown-linux-gnu.spk
wireguard-1.2.13-aarch64-apple-darwin.spk
wireguard-1.2.13-x86_64-apple-darwin.spk
wireguard-1.2.13-x86_64-pc-windows-msvc.spk
wireguard-1.2.13-aarch64-unknown-linux-musl-sr6110.spk   ← compat.devices: ["sr6110"]
```

设备后缀来自该包 manifest 的 `compat.devices[0]`。通用包没有 `compat`，任何设备都能装；
`sr6110` 变体只装到兼容标识为 `sr6110` 的设备。macOS 的包由 `macos-15` runner 出，
仓库变量 `BUILD_MACOS=false` 时发布流水线会整体跳过它们。

## 平台差异

| | Linux 内核后端 | Linux / macOS 用户态 | Windows |
|---|---|---|---|
| 建接口 | `ip link add type wireguard` | gotatun 自己建（macOS 是 `utunN`） | gotatun + wintun |
| 配地址 / MTU | `ip addr` / `ip link set mtu` | `ip` / `ifconfig utunN` | `netsh interface ipv4` |
| 网段路由 | `ip addr add` 自带 | macOS 额外 `route -n add -net` | 适配器掩码自带 |
| 放行端口 | iptables INPUT | macOS 默认防火墙关着，不配规则 | `netsh advfirewall` |
| 转发 | `ip_forward` + iptables FORWARD | `sysctl net.inet.ip.forwarding` | `netsh ... forwarding=enabled` |
| NAT（对端出网） | iptables MASQUERADE | **不做**，交给宿主自己的 pf | **不做** |
| 生命周期自愈 | `wg-lan-fix.sh` 每 30 秒 | 只看 gotatun 活没活 | 看 gotatun + 每 30 秒重放 peer |

macOS 上没有内核模块，也没有 `wg-lan-fix.sh`（那三个坑是厂商固件特有的），所以
`WG_LAN_FIX` 在 macOS / Windows 上不起作用。两边也都**不写 NAT 规则**：对端能到
宿主所在的 LAN（靠转发），要对端从宿主出网就在宿主机自己的 pf / ICS 里配。



```
wireguard-1.2.13-x86_64-unknown-linux-musl.spk
wireguard-1.2.13-aarch64-unknown-linux-musl.spk
wireguard-1.2.13-armv7-unknown-linux-musleabihf.spk
wireguard-1.2.13-x86_64-unknown-linux-gnu.spk
wireguard-1.2.13-aarch64-unknown-linux-musl-sr6110.spk   ← compat.devices: ["sr6110"]
```

设备后缀来自该包 manifest 的 `compat.devices[0]`。通用包没有 `compat`，任何设备都能装；
`sr6110` 变体只装到兼容标识为 `sr6110` 的设备。

## 布局

```
.plugin.json              platforms + variants（sr6110 变体只在 aarch64 上多出一个包）
build.json                构建配方（artifact: out/{platform}/wg-tool）
build.sh                  打包前编译：wg / gotatun / Windows 插件；sr6110 只拷预编译 ko
package/
├── manifest.json         平台无关的清单（入口与 hook 在 platforms/，变体由构建注入）
├── payload/
│   ├── bin/
│   │   ├── wireguard.sh  Linux/macOS 生命周期：prepare / up / down / status
│   │   ├── wireguardd.sh 被监督进程：启动时建隧道 + 前台看守；能力钩子也是它（hook）
│   │   └── wg-tool       unix 的 wg 工具（构建产物）；Windows 上是 wg-tool.exe
│   ├── lib/
│   │   ├── svcd-plugin.sh    协议壳（sdk/shell 副本）
│   │   └── wireguard-lib.sh  设置/密钥/peer/后端判定 + Linux/macOS 平台层
│   └── web/                  管理页面（静态，无构建步骤）
platforms/
├── unix.json             sh 入口：interpreter / exec / lifecycle / 五个 hook
└── windows.json          exe 入口：payload/bin/wg-tool.exe 的 run/prepare/stop/status/hook
win/                      Windows 插件本体（Rust，独立 crate，不进 package/）
├── Cargo.toml
└── src/                  设置、peer、密钥、UAPI 命名管道、gotatun、netsh、看守、钩子
variants/
├── sr6110/payload/bin/
│   ├── wireguard.ko    SR6110 内核模块：唯一预编译件（要对着厂商内核树编），带 SHA256SUMS
│   └── wg-lan-fix.sh   内核后端的 LAN 自愈（每 30 秒一拍 `--once`）
└── universal/payload/bin/gotatun   通用包的用户态引擎（构建产物；Windows 是 gotatun.exe）
vendor/gotatun-0.9.2/     gotatun 源码（MPL-2.0），打包前编译
vendor/wireguard-tools/   wg 源码（GPL-2.0），打包前编译
vendor/prebuilt/x86_64-pc-windows-msvc/
                          wintun.dll（WireGuard LLC 的 Prebuilt Binaries License），
                          构建时内嵌进 wg-tool.exe，首次运行释放到 data/
tests/darwin-platform.sh  macOS 平台层测试：假 uname/ifconfig/route 跑真实脚本
```

`payload/` 是**所有包共用**的那一半；`variants/<unit>/` 只进那个单元的包：内核模块和
LAN 自愈只给 `sr6110` 的包，`gotatun` 只给通用包——放错地方打包器会直接拒绝，不用
靠 `build.sh` 记得删。

## 运行方式

| 动作 | 做什么 |
|---|---|
| `lifecycle.start`（`wireguard.sh prepare`） | 生成服务端密钥、迁移旧配置、等 LAN 口拿到 IPv4、解析 `WG_LAN_IF=auto`。必须退出，不建接口。 |
| `exec`（`wireguardd.sh start`） | **被监督进程**：启动时 `wireguard.sh up` 把隧道拉起来（gotatun 因此是它的子进程，宿主停服按进程组收走），然后在前台看守。没有协议通道（`exec.ready` 是 `exec`）。 |
| 能力钩子（`wireguardd.sh hook <能力>`） | 管理页面的 `state` / `save_settings` / `add_peer` / `remove_peer` / `peer_config`：宿主每次 `tools/call` 起一次本脚本，`arguments` 从 stdin 读，stdout 就是这次调用的文本结果（svcd #342）。 |
| 看守循环 | 内核后端：每 30 秒做一拍 `wg-lan-fix.sh --once`（厂商固件会刷回 `rp_filter` / 策略路由），跑完就退，不留常驻子 shell；用户态后端：`gotatun` 死了就重建。所以**内核后端稳定态就这一个进程**，用户态多一个 `gotatun`（VPN 引擎本身）。 |
| 保存设置 | `save_settings` 只把设置落盘；动了接口 / 端口 / 网段 / 地址 / MTU 时回 `{"restart":true}`，由页面调 `POST /api/v1/services/wireguard/restart`，宿主停整组 → `stop` 撤干净 → `start` → 重新起看守。钩子自己既不起进程也不杀进程组。 |
| `lifecycle.stop` | 进程消失**之后**收尾：撤规则、清 `ip rule` / table 200、停 gotatun、`ip link del wg0`。 |
| `lifecycle.status` | 一行 JSON（`running` / `impl` / `listen_port` / `peers` / `lan`），给 `svc status` 的 probe 用。 |

**同一张表在 macOS 和 Windows 上的落点：**

- macOS 的 `lifecycle.stop` 不删接口（utun 归 gotatun，进程退出就没了），只删
  `route -n` 加的网段路由、停 gotatun；`prepare` 不等 LAN（默认路由网卡开机就在）。
- Windows 上整张表都由 `wg-tool.exe` 承担：`run` / `prepare` / `stop` / `status` /
  `hook <能力>`。stdin 收 arguments JSON、stdout 出结果文本的契约和 shell 版一致。
  钩子同样只改状态；需要重建隧道时回 `{"restart":true}`，由页面调宿主 restart。

密钥全部在插件目录内、首次启动自动生成：

| 文件 | 用途 |
|---|---|
| `data/wg/server.key` / `server.pub` | 服务端身份；`server.pub` 显示在管理页，也写进每个客户端配置 |
| `data/peers.tsv` | peer 列表（含客户端私钥，0600）；每行 `id 名称 隧道地址 公钥 私钥 创建时间` |
| `data/settings` | 管理页面保存的隧道设置（0600，shell 可 source 的 `KEY=value`），含 `WG_IMPL` / `WG_LAN_FIX`（后者只对内核后端的 LAN 自愈有效，`gotatun` 的隧道没有网桥那个坑，不做自愈） |
| `data/gotatun.pid` | 用户态后端的进程号；`stop` 时校验命令行后再杀（防 pid 复用） |
| `data/wireguardd.pid` | 看守（被监督进程）的进程号；能力钩子是另一个进程，靠它回 `status.guardian`（同样校验命令行） |

日志只写 stderr，宿主落到自己的日志目录（Linux 默认 `/var/log/svcd/wireguard.log`）。
`gotatun` 的 stdout 也改道 stderr——stdout 是宿主收日志的地方（没有协议通道，能力走钩子）。

## 管理页面

1. **概览**：顶部一张状态条加四张统计卡（接口、监听端口、活动 / 总 peer 数、服务端公钥，
   点公钥即可复制），右上角有立即刷新按钮。
2. **隧道设置**：分成「接口与网络」「客户端配置」两组。内网接口、监听端口、隧道网段、
   服务端地址、MTU、策略路由表号，以及客户端连接地址、DNS、AllowedIPs、
   PersistentKeepalive。涉及接口 / 端口 / 网段 / 地址 / MTU 的改动会重建隧道
   （连接短暂断开）；有未保存改动时卡片右上角会提示。
3. **多个 peer**：填名字添加，自动分配 `10.99.0.x` 地址、生成客户端密钥并应用。
   每个 peer 显示成一张卡片，带隧道地址和公钥，可以查看二维码 / 客户端配置、删除；
   删除前会弹主题化的确认框。
4. **二维码**：客户端配置含 `PrivateKey`、`Address`、可选 `DNS`，以及服务端的
   `PublicKey`、`Endpoint`、`AllowedIPs`、`PersistentKeepalive`；弹窗里二维码和配置文本
   并排显示，可复制或下载 `.conf`。
5. **状态**：运行中会显示当前后端（`内核模块` / `gotatun`）和活动 peer 数。

约束与提示：

- 隧道网段目前只支持 `/24`（peer 地址按最后一段顺序分配）。
- `内网接口` 默认 `auto`：br0 → br-lan → 任意带 IPv4 的网桥 → 默认路由口；
  解析不到再退回 br0。也可以直接填接口名。
- `客户端连接地址` 填域名/IP 时自动补监听端口，也可以写 `host:port`；IPv6 写 `[addr]:port`。
- 已经有 peer 时不允许改隧道网段；先删 peer 再改。
- 服务端地址不能和已分配的 peer 地址重复。
- 删除 peer 会同时从内核/UAPI 与 `peers.tsv` 里移除。
- 改监听端口或连接地址不会改写已经导出的客户端配置；重新打开该 peer 的二维码即可。
- 页面里的 peer 私钥通过 capability 返回给页面用于生成二维码；peer 列表只显示公钥。

## 安装

通用包直接装（`compat` 为空，任何设备可装）：

```sh
plugin install wireguard-1.2.13-aarch64-unknown-linux-musl.spk
plugin start wireguard
```

SR6110 用变体包，并且要先写设备兼容标识（只做一次）：

```sh
svc compat init --device sr6110
plugin install wireguard-1.2.13-aarch64-unknown-linux-musl-sr6110.spk
plugin start wireguard
```

macOS 和 Windows 上装同一份插件、同一个页面；两边都要管理员权限（macOS 建 utun、
Windows 建 wintun 适配器），宿主以服务身份跑时天然满足。Windows 上如果 svcd 是
普通用户起的，wintun 会报 `拒绝访问 (0x5)`：在管理员终端里跑一次
`svcd install-service --target scm` 再 `sc start svcd`，插件数据留在原地。

Linux 的 userspace 后端（gotatun）要 CAP_NET_ADMIN：用 root 跑 svcd（`sudo svcd
install-service` 或 `sudo svcd --install`）。普通用户 `svcd run` 下 TUN 会报
`Operation not permitted`，插件现在会在启动前明确报「没有 CAP_NET_ADMIN」，并把原因
写进状态页，而不是循环重试。

打开管理页面，先填“客户端连接地址”（客户端要连的公网域名/IP），保存；然后添加
peer、扫码。

**和旧服务不要同时开**：旧固件的 `svc wireguard start` 也会建 `wg0` 和同一组规则。
切换时先 `svc wireguard stop && svc wireguard disable`，再启动插件。

## 构建

和 `meow` / `sshd` 一样，**打包前从 `vendor/` 源码编译**，只有 SR6110 的内核模块是预编译件。

```bash
# 只打本机三元组的通用包（需要该三元组的 C/Rust 工具链）
plugin-tools build --platform x86_64-unknown-linux-musl

# 只打 sr6110 变体（aarch64 musl；ko 与 LAN 自愈来自 variants/sr6110/）
plugin-tools build --device sr6110 --platform aarch64-unknown-linux-musl

# 一次打出全部 7 个平台包 + sr6110 变体
plugin-tools build
```

`--platform` 不带 `--device` 时只打该平台的通用包；变体必须显式用 `--device` 指定，
产物名才会带 `-sr6110`。

每个单元都要先把 `wg`（Linux / macOS）和 `gotatun`（除内核变体的所有单元）从源码
编出来，工具链走仓库那张唯一的表 `tools/cross-env.sh`（`build.sh` 里
`svcd_cross_apply`），目标机器要提前装好 `rustup target` 和对应的 musl 交叉 gcc
（`tools/cross/install.sh <triple>` 会装到 `/usr/soft`）。Linux 的 `gotatun` 用
`aws-lc-rs`，还需要 `cmake` / `clang` / `perl`；macOS / Windows 换成纯 Rust 的
`ring`，省掉 cmake 那一路，Windows 上也不用 NASM。

macOS 的包要在 macOS 上编（`wg` 要 clang + 系统 SDK）；`x86_64-apple-darwin` 在
arm64 的 runner 上用 `clang -arch x86_64` 交叉。Windows 的包要在 Windows 上编：
`gotatun.exe` 与 `wg-tool.exe` 都是自足 exe，wintun.dll 在构建时从
`vendor/prebuilt/x86_64-pc-windows-msvc/` 内嵌进去，不需要额外拷 DLL。

不想在宿主装工具链：有 docker 的 WSL/Linux 上用 `tools/pack.sh wireguard all`（含变体），
它给 `build.sh` 的是 `SVCD_DOCKER=1`，编译全在 rust-cross 镜像里做。CI 也是从源码编。

## 后端与自愈的边界

- 后端由**包里带了什么**决定：`wireguard.ko`（sr6110 变体）走内核，`gotatun`（通用包）
  走用户态。不探测宿主是否碰巧加载了 wireguard 模块——同一台机器上行为不该漂移。
- `WG_LAN_FIX=auto`：只有**内核后端**跑 `wg-lan-fix.sh`。那段逻辑是给厂商固件的三个
  坑写的（网桥数据通路、`rp_filter`、策略路由被刷回），用户态后端不需要。
- `WG_LAN_FIX=on/off` 可强制；`WG_IMPL=kernel/userspace` 可强制后端（排障用）。
- 两个值都在 `data/settings` 里，管理页面不暴露；改完重启插件生效。

## 从 1.0 / 1.1 升级

- 1.0 的 `<插件目录>/config` 只在还没有 `data/settings` 时读一次；之后只认管理页面。
- 1.0 单套对端密钥 `data/wg/peer.key` / `peer.pub` 会自动迁成 `peers.tsv` 的一条
  “旧客户端”，地址按新网段分配。
- 1.1 的 `data/settings` 没有 `WG_IMPL` / `WG_LAN_FIX`，升级后按默认 `auto` 处理；
  SR6110 上仍走内核模块。

## 已知取舍

- 密钥首次启动自动生成；删掉 `data/wg` 会换服务端密钥，所有客户端要重新扫码。
- 内核模块加载后不 `rmmod`：可能被别的使用者共享，卸载只删 `wg0`。
- `lifecycle.stop` 会清空 `WG_TABLE` 里的路由。这个表号归本插件使用。
- 规则用 iptables 而不是 nft（厂商内核 `# CONFIG_NF_TABLES is not set`）；用户态
  后端在没有 iptables 的桌面上只打日志，不影响隧道本身。
- 二维码库是 qrcode-generator 1.4.4（MIT），随包放在 `payload/web/qrcode.js`。
- `gotatun` 需要 `/dev/net/tun`（Linux）；内核没编 TUN 的机器会在启动时报错而不是
  静默失败。macOS 用内核自带的 utun，Windows 用 wintun。
- macOS / Windows 都不写 NAT：对端能到宿主所在的 LAN（靠转发），要从宿主出网得在
  宿主机自己的 pf / ICS 里配。`WG_LAN_FIX` 与 `WG_TABLE` 在这两个平台上不生效。
- Windows 的 wintun.dll 内嵌在 `wg-tool.exe` 里（首次运行释放到 `data/`），
  对应许可证随包在 `data/wintun-LICENSE.txt`；换 wintun 版本要同时更新
  `vendor/prebuilt/x86_64-pc-windows-msvc/SHA256SUMS`。
- Windows 的隧道是用户态：宿主强杀 `wg-tool.exe` 时 gotatun 可能留在后台，`stop`
  （生命周期收尾）会按 pidfile 再收一次。

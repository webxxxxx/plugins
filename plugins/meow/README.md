# meow — mihomo 兼容代理内核

把 [meow-rs](https://github.com/madeye/meow-rs) 编译成 svcd 插件。生命周期是
`start` / `stop` / `status`，启动后由 meow 自己提供 mixed 代理端口和 YACD 面板；
页面顶部的代理类型是一个能力（`mode`），Linux/macOS 上由短命钩子回答，没有协议通道。

同一份源码支持 Linux、Windows 11 和 macOS。入口的家族差异写在
`platforms/unix.json` / `platforms/windows.json` 里：Linux/macOS 用 `meow.sh`（POSIX），
Windows 用 `meow.ps1`（PowerShell），打包时合并进清单，见下面的「入口」。

## 平台与形态

透明代理的形态由配置里的顶层键 `proxy-mode` 选（缺省 `off`）；页面顶部的代理类型
`off` / `tun` / `tproxy` 就是它的三个取值 `off` / `pc` / `router`：

| 平台 | `off`：不接管 | `pc`：本机透明代理 | `router`：网关（LAN） |
| --- | --- | --- | --- |
| Linux | 只开 `mixed-port`（HTTP/SOCKS） | 有 nft 时用 `tproxy-port` + 托管 `output` 链；没有 nft 时用 `tproxy-pc` + `meow-pc-fw.sh` 的 iptables `output` 链（root；nftables 或 iptables） | 插件用 iptables nat `prerouting` 劫持 LAN 转发（root + iptables） |
| Windows 11 | 只开 `mixed-port`，`tun.enable` 关掉 | `tun:` → Wintun 适配器 + fake-ip（管理员权限） | 不支持（没有 iptables） |
| macOS | 只开 `mixed-port` | `tproxy-port` → pf（实验性，只拦 loopback） | 不支持（插件不装 pf 网关规则） |

`proxy-mode` 是插件自己的键，meow 不认识它、也不会用它。路由器那类固件内核常常
`# CONFIG_NF_TABLES is not set`、也没有 `nft` 和 `addrtype` 匹配，meow 内置防火墙
在 listener 启动阶段就会失败，所以网关只能走 `router`；本机 `pc` 没有 nft 时会
自动退到 iptables nat `OUTPUT`，不再要求机器必须有 nft。Windows 上反过来，本机
透明代理只有 TUN 一条路。

`off` 不启动 tun、也不开 tproxy：需要代理的软件自己指到 `mixed-port` 就行，系统流量
完全不动。`pc` / `router` 都要求足够的权限：Linux 的 nft/iptables 要 root，Windows 的
Wintun 要管理员。

**刚装好时就是 `off`**：`state` 里没有 `proxy-mode` 时缺省就是它，`start` 只开
`mixed-port`，不碰系统路由和 DNS。缺省不能是 `pc`——这时既没有订阅也没有可用的出口，
TUN / tproxy 一起就把整机流量导进一个转不出去的内核，表现就是断网。需要代理时在页面上
选一次 `tun` / `tproxy`，选择记进 `state`，升级和重启都还认。

托盘右键也能切：`off` / `tun` / `tproxy` 是同一个单选组（`mode`），`退出` 停服务；
双击图标打开面板。Windows 上这几项由常驻进程处理，切完直接生效；Linux/macOS 的
`mode` 是短命钩子、只写 `state` 并回 `restart=true`，需要页面（或一次 `svc restart meow`）
让新形态重建，托盘点击本身不会重启服务。清单同时声明了 `tray_state`（`tray.state`）：
宿主每 30 秒读一次当前模式，在窗口里改完模式后托盘的单选会跟上；托盘点击成功后宿主
会重载插件页，窗口和托盘不会各说各的。

## 入口：清单只写这个包是什么，入口按平台挑

`.spk` 从来不是跨平台的：打包器给每个包盖 `platform`，所以「跨平台」是源码级的
事实，manifest 是包级的产物。宿主的 manifest 又只有**一套** `exec` / `lifecycle` /
`interpreter`，而它们指的是脚本：POSIX 的要 `sh`，PowerShell 的要 `powershell`，
一个值不可能同时是两者。

所以 `package/manifest.json` 只留每个平台都成立的东西（身份、元数据、UI、config、
能力），入口按家族写在 `platforms/` 里：

```
platforms/meow.sh            生命周期脚本（unix 家族）
platforms/meow.ps1           生命周期脚本（windows 家族）
platforms/meow-fw.sh         网关形态的 nat 规则（unix 家族）
platforms/unix.json          unix 家族的清单差异：interpreter + exec + lifecycle
platforms/windows.json       windows 家族的清单差异
```

7 个平台只有 2 份覆盖：unix 的 6 个三元组共用 `unix.json`（`sh` + `meow.sh`），
Windows 用 `windows.json`（`powershell` + `meow.ps1`）。合并顺序是
`package/manifest.json` → `platforms/<家族>.json` → `platforms/<三元组>.json`（本例没有
第三层，7 个平台谁都不需要例外）：同名顶层键整段替换（`lifecycle` 是一个键），`id` /
`version` 不许改。

脚本本身**不在** `package/` 里：`plugin-tools build --platform X` 先把覆盖并入清单，
再把 `platforms/` 下属于 X 所在家族的文件复制进 `payload/bin/`（`.sh` → unix，
`.ps1` → windows），然后才打包。于是 Linux 包里只有 `meow.sh` / `meow-fw.sh`，
Windows 包里只有 `meow.ps1`，另一侧从头到尾没进过包。

Windows 上宿主于是这样起：

```
powershell -NoProfile -ExecutionPolicy Bypass -File payload\bin\meow.ps1 start
```

没有原生启动壳：逻辑就在两份脚本里，`meow.sh` 管 Linux 的 nft/iptables，
`meow.ps1` 管 Windows 的 TUN。

## 布局

```
vendor/meow-rs/                         源码
cfg/                                    配置层的小工具 meow-cfg（Rust，零依赖，两平台共用）
platforms/meow.sh                       unix 生命周期（构建时进 payload/bin/）
platforms/meow.ps1                      windows 生命周期（构建时进 payload\bin\）
platforms/meow-fw.sh                    router 形态的 iptables 规则（unix）
platforms/meow-pc-fw.sh                 pc 形态没有 nft 时的 iptables OUTPUT 规则（unix）
platforms/unix.json                     unix 家族的清单差异（sh + meow.sh）
platforms/windows.json                  windows 家族的清单差异（powershell + meow.ps1）
build.json                              cargo 构建配方
build.sh                                平台映射与产物复制（内核 + meow-cfg）
package/
├── manifest.json                       平台无关的清单：身份、元数据、UI、config、能力
└── payload/
    ├── config.yaml                    我们自己那份配置的模板（安装后就是 <插件目录>/config）
    ├── bin/                            内核二进制 + meow-cfg（构建产物）+ 合入的脚本
    ├── web/index.html                  控制台「打开」入口：顶部代理类型 + 订阅管理，下面 iframe 嵌 9090/ui/
    ├── cn_domains.yaml                 rule-provider
    └── yacd/                           面板静态文件
```

装好之后插件目录里是三个文件：`config`（我们自己的配置：端口、DNS、规则集、监听器，
`plugin editconfig meow` 编辑它）、`data/config.yaml`（meow 实际启动用的那份，插件每次
`start` 从 `config` 渲染出来，订阅那几块也在它里面）和 `state`（插件自己的代理类型缓存）。

设备上安装要留大约**两倍包大小**的空闲空间：宿主要把新版本整份解开（每个平台 12–15 MB），
这期间旧版本还在，装完才删。分区只剩十几 MB 时会报 `not enough space to install: need …`；
先腾地方，或者备份 `config` / `state` 之后卸掉旧版本再装。二进制已经是 `opt-level = "z"`
+ LTO + strip，10 MB 左右基本就是这个功能集的下限，包里其余是 yacd 面板和 130 KB 的
`Country.mmdb`。

打包前会清掉别的平台留下的同名产物（`meow` ↔ `meow.exe`），所以每个平台的包
里只有自己那份内核。

`payload/yacd/` 是 YACD 的静态文件，其中 `sw.js` 会用 navigate 回退把 `/ui/` 的导航交给
预缓存的那份 `yacd/index.html`。改了外壳（比如主题同步用的 `theme-bridge.js`）就必须把
`sw.js` 里 `index.html` 的 `revision` 换成新文件的 md5，否则装到设备上、用户浏览器里
还是旧外壳，看着就像“没生效”。`tools/meow-config-test.sh` 有一步守着这条。

## 运行方式

- `mixed-port: 7890`：HTTP/SOCKS5 混合代理（浏览器可以直接用它，`off` 形态只有它）。
- `external-controller: 127.0.0.1:9090`，YACD 在 `http://127.0.0.1:9090/ui/`。
- svcd 控制台的「打开」入口是我们自己的页面（`payload/web/index.html`）：顶部左边是品牌和
  运行状态，中间是**代理类型**分段开关（`off` / `tun` / `tproxy`），右边是**订阅管理**按钮；
  下面用 iframe 嵌 meow 自带的 YACD。面板地址按当前浏览器访问的
  主机名拼（`http://<当前主机>:9090/ui/`），`127.0.0.1` / `localhost` / 局域网地址都能用。
- 页面上的选择立刻生效，而且是**持久**的：它写进 `<插件目录>/state` 的 `proxy-mode`，
  插件关掉再开也按它走。当前平台不允许的形态（比如 Windows 上的 `tproxy`）会禁用对应按钮。
- 顶部还有一个**订阅管理**按钮：点开是一个弹层（`<dialog>`），里面是 meow 自己那份
  `/ui/sub.html`，添加 / 刷新 / 删除订阅走的还是 `/api/subscriptions`。订阅页把每条订阅
  显示成一张卡片：名称、链接、节点 / 分组 / 规则数量、最近更新时间，以及刷新 / 删除按钮；
  删除前会弹一个主题化的确认框，不再用浏览器原生的 `confirm`。弹层用右上角的 `×`、Esc 或
  点弹层外面都能关。YACD 里那个浮动订阅按钮已经去掉——入口只在页面顶上。
  弹层外壳和订阅页也跟着主题换：打开时用 `?theme=` 把当前主题带过去，弹层开着时主题
  变了再用 `postMessage` 同步（订阅页在 iframe 里，自己读不到外层的主题）。
- 弹层底部有**导入旧配置**：选一份旧的 `config.yaml`，插件只取里面的 `proxies` /
  `proxy-groups` / `rules` 三块合进运行时那份（`data/config.yaml`），我们自己的 `config`
  和面板里的订阅列表都不动；合完自动重启一次按新节点起来。它是能力 `import`（参数
  `yaml` 是文件内容原文），合并用的是 `meow-cfg import`，和渲染走同一条路（`pre-rules`
  照样并到 `rules` 头上）。合出来的配置先让 `meow -t` 认一遍，不认就退回原来那份并在
  弹层里说明原因。文件走宿主的**上传接口**（`POST /api/v1/blobs`，流式落盘），能力收到的是
  `{"$blob": id, "path": "…"}`——多大都不占 RPC 的请求体额度；老宿主没有这个接口时才退回
  把内容直接塞进参数，那种情况上限是转义后 900 KB（宿主的能力帧上限 1 MiB）。
- 顶部这一栏的深色 / 浅色跟着 **YACD 里切的主题**走，不跟系统偏好：YACD 把主题写在它
  自己的 `<html data-theme="dark|light|auto">` 上，`yacd/theme-bridge.js` 盯着这个属性，
  变了就用 `postMessage` 报到外层页面（两边不同源，读不到彼此的 DOM 和 localStorage），
  `auto` 按系统偏好折算。外层页面把最近一次的主题存在自己的 `localStorage` 里，刷新时
  先按它上色，等 iframe 报到再对齐。`/ui/sub.html` 单独打开时也一样认 `?theme=`，
  没有就跟系统偏好。
- 面板是 meow 自己在 `:9090` 上开的；如果宿主是用 https 打开的，浏览器会拦掉这个
  http iframe（控制台本身走 http 就没这个问题）。
- 默认只做 `DIRECT` 直出；在配置里加 `proxies` 并把 `rules` 的 `MATCH`
  改到代理组后即可用面板切换。

清单里 `exec.ready` 是 `exec`，`exec.args` 是 `run`——脚本最后 `exec` 掉自己，所以**被监督的
pid 就是 meow 本身**，`ps` 里只有一个进程（不再有看护 shell）。三段生命周期各管一段：

- `lifecycle.start`（`prepare`，每次 spawn 之前跑一次、必须退出）：迁移、播 geo 库、生成
  config、按形态写受管键，再跑 `meow -t` 校验；选中的形态起不来就先降成 off，别让插件起不来
  （页面打不开就什么也改不了）。
- `lifecycle.started`（就绪之后、Running 之前跑一次）：router 形态等 tproxy 端口监听、再挂
  LAN 的 iptables；Linux 的 pc 形态确认 tproxy 真的在监听（nft 或 iptables 引擎），无 nft
  时再挂本机 `OUTPUT` 规则；失败即本次启动失败，宿主会停整组、跑 `stop`。
- `lifecycle.stop`（进程消失之后）：撤规则、删 pidfile；秒退（<10s）的崩溃顺手降成 off。

页面顶部的代理类型是一个能力（`mode`），挂的是短命钩子（`capabilities[].hook`，svcd #342）：
每次调用由宿主起一次 `meow.sh hook mode`，`arguments` 从 stdin 读、stdout 就是这次调用的
文本结果。钩子**只写 state** 并回 `{"restart":true}`，页面再调 SDK 的 `ui.restartSelf()`
（内部是 `POST /api/v1/services/meow/restart`），由宿主停整组 → 跑 `start` 按新形态重写
受管键 → 重新 `exec` meow。钩子既不起进程也不杀进程，所以一次切换中间不会出现
「配置已改、进程还没换」。

Windows 上 pwsh 不能 `exec`，那边仍是 `ready: notify` + 协议 1 通道 + `meow.ps1` 自己的看护
循环，2 个进程是它的地板（`platforms/windows.json`）。

`import`（订阅管理弹层底部的「导入旧配置」）也是能力：Linux 上同样挂短命钩子
（`meow.sh hook import`），Windows 上走协议通道——两边的 `platforms/*.json` 各自声明交付
方式（基础清单里一份 `capabilities`，unix 覆盖层给它加 `hook`）。它只写运行时配置，不碰
`state`，所以回的是 `{"ok":true,"proxies":N,"groups":N,"rules":N}` 这类结果，重启由页面
调 `ui.restartSelf()`。

`stop` 在进程退出之后跑：宿主负责终止（Unix 进程组 SIGTERM → 10 秒 → SIGKILL；Windows 直接
强杀整棵树），`stop` 只收尾——先撤 TProxy 规则，再删掉强杀留下的 pidfile，它不杀进程；
`status` 输出一行 JSON。

启动等待是**事件驱动**的，不是固定睡眠：拉起子进程后每 100 ms 问一次——`off` 形态等
`mixed-port` 能连上（meow 通常 60 ms 就在监听了），`pc` 形态等 `meow-tun*` 上的路由真的出现；
进程没了立刻算失败，`pc` 3 秒还没见到 TUN 网卡也直接放弃（没提权 / 没 Wintun 就不用等满 10 秒）。
提权与否在**起内核之前**就看（管理员，或以服务方式跑的 LocalSystem）：没提权时 tun 根本不试，
页面立刻拿到原因，不用等 meow 把 5 个网卡名挨个撞完（实测那一下要 4 秒）。
TUN 的收尾（撤 `auto-route` 装的路由、把被 meow 改成 loopback 的网卡 DNS 恢复回去）也只在
「上一次或这一次是 `pc`」时才做——`off` 形态起停都不再为那几次 CIM 查询付 0.5 s 的冷启动。

## 配置

三个文件，各管各的：

| 文件 | 谁改 | 放什么 |
| --- | --- | --- |
| `<插件目录>/config` | 你（`plugin editconfig meow` / 直接编辑） | **我们自己的配置**：端口、DNS、规则集、监听器、面板、`pre-rules` / `sub-rules`……唯一真源。可以写 `@DATA@` / `%DATA%` 占位符，渲染时才换成真路径 |
| `<插件目录>/data/config.yaml` | 插件（每次 `start` 渲染）+ meow（加/刷新订阅时重写） | meow 实际启动用的那份：`config` 渲染出来的，加上订阅生成的 `proxies` / `proxy-groups` / `rules`。**别手改**，下次启动会被盖掉 |
| `<插件目录>/state` | 插件（页面上的代理类型） | 只缓存 `proxy-mode`。是插件的状态，不是给你编辑的配置 |

渲染这一步是 `payload/bin/meow-cfg`（Rust，零依赖，Linux/Windows 同一份实现）：把 `config`
里的占位符换成真路径，再把上一份 `data/config.yaml` 里订阅生成的那几块原样搬进来；内容没变
就不落盘。所以：

- 你改 `config` → 重启插件（或 `plugin restart meow`）→ `data/config.yaml` 跟着重渲；
- 面板上加/刷新/删订阅 → meow 只重写 `data/config.yaml`，**`config` 一个字不动**；
- 有规则必须排在订阅那几千条**前面**（典型是 `SUB-RULE,cn-direct`，让 `sub-rules` 里的
  CN 直连先命中），写 `config` 的 `pre-rules`：渲染时并进 `rules:` 的头部，订阅刷新冲不掉
  它。已经在里面了就不写第二遍，所以重启多少次都只有一条；
- 想把 `config` 恢复出厂：删掉它再 `plugin restart meow`（`data/config.yaml` 里的订阅还在）。

「有没有订阅内容」看的是键在不在：订阅删干净之后 meow 写的是 `proxies: []`，那是「确实没有
节点了」，不会把 `config` 里旧的节点搬回来；而 `null` / `~` / `{}` 是 meow 对「这个段没设过」
的序列化，当它没写，这时候 `config` 里自己写的那份照用（老布局就是把自己贴的节点写在 `config`
里的，升级上来不用动）。

`config` 里那几个**受管键**（`mixed-port`、`tun`、`dns`、`tproxy-port`、`routing-mark`、`listeners`
里那条 tproxy）由插件在每次 `start` 时按形态写进 `config`，再渲染到 `data/config.yaml`，你
不需要填；其余内容（订阅、规则、注释）原样保留。切形态（页面上的 off / tun / tproxy）只动
这几个键：

- 那条 tproxy 入口在 `off` / `pc` 形态下会被摘掉（顶层 `tproxy-port` 和它抢同一个端口），
  切回网关形态时补回来：**端口用上次那个**（记在 `state` 的 `tproxy-port`），不会重置成默认
  的 `7893`；`max-connections` 给到 `4096`（监听器自己的缺省是 256，几个家庭设备就打满）。
  你在那条入口里手加的其它字段（`udp`、`cipher`…）在切形态时会被重写掉——那里是插件生成的；
- `dns.listen` 跟着形态走：`off` / `pc` 把地址收回 `127.0.0.1`、**端口保留你配的那个**（模板是
  `1053`），网关是 `0.0.0.0:<dns-port>`。老版本曾在切回 `off` / `pc` 时把端口硬写成 `5353`；
  现在不会了，而且启动前发现 `5353/udp` 已被别人（常见是 avahi/mDNS）占用时会迁到 `1053`；
- `tproxy-port` / `routing-mark` 在 `off` 下会被删掉，切回 `pc` / 网关时按配置或 `state` 的
  值补回来（值会回来，原来那行的行尾注释不会）。
`mixed-port` 以你写的为准：插件只在你没写的时候补 `7890`。`routing-mark` 也一样：配置里是
数字就沿用，是 `null` 或者没有，就按 `state` 里的值、再退到 `9527`——meow 自己的出向靠它打
`SO_MARK`，router 形态下 `meow-fw.sh` 的 `-m mark --mark <它> -j RETURN` 也认这个值，空着
两边就对不上。

- 第一次安装时 `config` 从包里的 `payload/config.yaml` 生成（原样，占位符留着）；`@DATA@` /
  `%DATA%` 在渲染进 `data/config.yaml` 时才换成真实数据目录——不换的话 meow 会拿
  `@DATA@/Country.mmdb` 去找 GeoIP 库，加载失败后整份配置都起不来，面板添加订阅的接口会报
  HTTP 400。老版本生成过的配置里已经是绝对路径，也一样用；
- meow 保存配置时会把整份 **`data/config.yaml`** 重写一遍（面板上「添加订阅」就走这条路：
  `POST /api/subscriptions` 之后它把内存里的那份 raw 序列化回文件）。0.21.2 实测的行为：
  - 注释全没（整行的和行尾的都算），顺序按它自己的结构体重排，引号规范化；
  - 没设过的键全部摊成 `null`。`routing-mark` 就是这么变成 `null` 的：加订阅时文件里没有
    这个键，它内存里就没有值，写回时按「这个段没设过」序列化；下次 `start` 插件会补回数字；
  - `proxies` / `proxy-groups` / `rules` **被订阅内容整体替换**：订阅里没带 `rules:` 就变成
    `rules: []`（代理只剩兜底那条）。插件启动时会在 stderr 提示一句，并指向
    `data/config.yaml.bak`——meow 每次保存前把旧文件改名过去，只有一代。这几块本来就归订阅
    管，所以 `config` 里的东西不会被它冲掉：真要在本地补规则，写 `config` 的 `sub-rules`，
    或者关掉订阅自己写 `proxies`；
  - 它不认识的顶层键直接丢弃（实测 `unified-delay`、`tcp-concurrent`、`find-process-mode`、
    `global-client-fingerprint`、`profile:` 都没了）；`dns` / `sniffer` / `listeners` / `tun` /
    `geodata` / `rule-providers` / `proxy-providers` / `hosts` / `sub-rules` 的值都保留，只是
    没填的字段摊成 `null`，`listeners:` 的条目改成顶格写；
  - 有两处是「接受但忽略」（日志里有 WARN）：`tun.stack`、`sniffer.force-dns-mapping`。
  插件这边只兜底、不假装能拦住它：每次 `start` 把受管键按形态重新写进 `config`、再渲染一遍
  `data/config.yaml`（`routing-mark` 从 `null` 修回数字），`listeners:` 里那条 `type: tproxy`
  的入口在 `pc` / `off` 形态下摘掉（条目顶格写也认），`tun: null` 这种空占位和真块撞成两份时
  清掉占位那份——不清的话 YAML 直接 `duplicate entry with key "tun"`，meow 一个字符都不认，
  插件就再也起不来；
- 包里带了两份数据文件，第一次启动会放进数据目录，已经有的不动（可能是 meow 自己更新过的）：
  `Country.mmdb`（约 130 KB 的精简库）和
  `cn_domains.yaml`（`rule-providers` 里那份域名表）。后者非放数据目录不可：meow 的
  `file` 型 provider 的 `path` 相对数据目录解析，不许指到数据目录外面，留在安装目录里
  等于没带，每次启动都会报 `rule-provider 'cn_domains': payload prefetch failed`，
  那条 `RULE-SET` 也就一直是空集。那张表是 meow 的**古典写法**（`DOMAIN-SUFFIX,…` /
  `DOMAIN,…` / `DOMAIN-WILDCARD,…`），所以 `behavior` 必须是 `classical`：写成 `domain`
  会把每条原样当成一个域名塞进 trie，`DOMAIN-SUFFIX,00cdn.com` 变成一条永远匹配不到的
  字面域名——不报错、不给警告，规则集等于空的。1.3.6 之前写下的 `domain` 会在启动时就地
  改成 `classical`，别的 provider 不动。同理，`listeners: null`（router 形态补 tproxy 入口时
  会撞上）也是先把空段换成真块头再补，不让同一个顶层键出现两次；
- meow 只在自己的家目录（`<插件目录>/data`）里找 geo 库和 provider 的表。把同名文件放在
  `config` 旁边（`<插件目录>/Country.mmdb` 这种，手搭的那套就是 config 和库放一个目录）
  也行：启动时会搬进数据目录，已有的不覆盖。`GeoLite2-ASN.mmdb` 和 `geosite.dat` 都没有
  时会各放一个**空文件**占位——meow 只在文件缺失时才去 GitHub 下，而 GEOIP / GEOSITE /
  IP-ASN 规则一用到就下，设备的上游还没通时那一段会一直卡着。空的代价：GEOSITE 规则
  不命中（跟没库一样），IP-ASN 规则会当场报「GeoLite2-ASN 库加载失败」而不是卡在下载上；
  真有库就替换掉这两个空文件；
- 从 1.2/1.3 升级：旧的 `<插件目录>/meow.yaml` 会被搬回 `config`，旧的 `proxy-mode` 搬进 `state`；
- 1.3.11 / 1.3.12 出厂模板带进来的那套 DNS `fallback`（`dns.google` / `1.1.1.1` 的 DoH +
  `8.8.8.8` 的 DoT）会在启动时连 `fallback-filter` 一起删掉：国内连不上它们，留着只会让每个
  境外域名等满 5 秒、最后拿一条空答案。只删这三条齐全的那种，用户自己换过的 fallback 不动。
  1.3.13 起的模板里本来就没有这段。
  1.3.13 起的模板里本来就没有这段。
- 更老的布局（开关和订阅写在一起）也认，插件会把自己的键摘出来放进 `state`；
- 从 1.3.12 及更早版本升级：那会儿 `config` 就是 meow 自己的那份（订阅写进来的节点、规则都
  在里面）。升级后它原样变成「我们自己的配置」，第一次启动时连同里面的节点和规则一起渲染
  进 `data/config.yaml`，行为不变；之后订阅再变就只改 `data/config.yaml`，`config` 里那份旧
  副本会被订阅那份盖住（订阅删干净时以 `data/config.yaml` 的 `proxies: []` 为准，不会复活）。
- 想把 `config` 恢复出厂：删掉它再 `plugin restart meow`（`data/config.yaml` 里的订阅还在）。

### proxy-mode：填一个键，其余自动

页面顶上只有三个值：`off` / `tun` / `tproxy`，落盘永远是 `state` 里的 `proxy-mode`：

| 页面上的代理类型 | `proxy-mode` | 含义 |
| --- | --- | --- |
| `off` | `off` | 不启动 tun，也不开 tproxy：meow 只当普通 HTTP/SOCKS 代理（`mixed-port`） |
| `tun` | `pc` | 本机透明代理：Windows 走 TUN + fake-ip；Linux/macOS 走 tproxy（Linux 有 nft 用 nft，否则 iptables） |
| `tproxy` | `router` | 网关：iptables 劫持 LAN，只有 Linux 有（Windows 上页面会把这个选项标成「仅 Linux」） |

`<插件目录>/state` 里只有一行：

```yaml
proxy-mode: off         # off | pc | router（Windows 只认 off / pc）；刚装好的缺省值
```

`config` 里跟形态有关的键（默认值，插件按形态写）：

```yaml
mixed-port: 7890        # HTTP + SOCKS 同一个口，off 形态下只有它
tproxy-port: 7893       # Linux 的 pc 形态用；Windows 走 TUN
routing-mark: 9527      # 出向 SO_MARK：Linux pc 由 meow 自己打，router 由 meow-fw.sh 认
```

网关形态（`router`）还要两个插件自己的参数，默认 `br0` / `1053`，要改就写进 `state`：

```yaml
lan-interface: br-lan   # 被劫持的 LAN 网口
dns-port: 1053          # 劫持 LAN DNS 用的端口
```

| 形态 | 平台 | 插件自动写进 `config` |
| --- | --- | --- |
| `off` | 全部 | 关掉 `tun`，删掉 `tproxy-port` / `routing-mark`，只留 `mixed-port` |
| `pc` | Windows | `tun.enable` / `auto-route` / `dns-hijack: [any:53]` + `dns.enhanced-mode: fake-ip` + `fake-ip-range`（TUN 和 fake-ip 必须成对，缺一个 meow 一条路由都不装） |
| `pc` | Linux / macOS | `tproxy-port` + `routing-mark`，并关掉 `tun` |
| `router` | Linux | 关 `tun`，`dns.listen: 0.0.0.0:<dns-port>`，`listeners:` 里没有 tproxy 入口时补一条（`firewall: false`） |

切形态就一条路：页面上选一下（写 `state` → 重启 meow，几秒钟，插件本身不用重启）。
从 `router` 切回 `pc` / `off` 时，网关形态留下的东西会一起收掉：`stop` 先撤残留的 nat
规则（不留指向死端口的劫持），下一轮再摘掉 `listeners:` 里那条 `tproxy` 入口、把
`dns.listen` 从 `0.0.0.0:<dns-port>` 还原成 `127.0.0.1:<同一个端口>`——那条入口留着，`pc` 的
顶层 `tproxy-port` 就和它抢同一个端口，meow 会报 `port 7893 already used by listener`
直接起不来。注意 `dns.listen` 的端口是桌面上的常用冲突点：`5353/udp` 通常被 avahi 占着，
模板因此用 `1053`；自定义端口被占用时插件会报错让你换，而不是静默降级。

**选中的形态起不来就自动降成 `off`**：TUN 没权限、`listeners` 冲突、端口被占、配置校验
不过，这些都会让 meow 起不来，宿主重启还是同一堵墙，插件和页面于是永远打不开。这时插件
把 `state` 里的 `proxy-mode` 改成 `off` 再起一次（只开 `mixed-port` 当普通代理），日志里
留一行「…形态没起来，代理类型已经降成 off」。原因修好之后在页面上重新选 tun / tproxy 就
行。已经跑了一阵才退出的按真退出处理（把 rc 交给宿主），不会把跑过的形态悄悄降级。

### 面板不用登录

订阅里常常自带一个 `secret`，YACD 于是每次弹登录框。页面的 `mode` 能力会把这个 `secret`
读出来，拼进 iframe 的 URL（`…:9090/ui/?secret=…`），所以面板打开就是登录状态。
订阅管理弹层同理：`/ui/sub.html?embed=1&secret=…`，第一次打开这个页面时也不用先在面板里
登录一遍。
想彻底关掉密钥：把 `config` 里的 `secret` 改成 `""` 再重启（模板的控制器监听
`0.0.0.0:9090`，只给本机用就改成 `127.0.0.1:9090`）。

## 本机透明代理（proxy-mode: pc）

### Linux

`pc` 形态按机器上可用的防火墙自动选引擎：

- **有 nft**：meow 见到顶层 `tproxy-port` 就自己装 nft `output` 链，退出时自己拆
  （RAII，崩溃残留的表下次启动会被清掉）。插件把 `tproxy-port` / `routing-mark`
  写进 `config`。
- **没有 nft、只有 iptables**：插件改写在 `listeners:` 里补一条 `tproxy-pc`
  （`listen: 127.0.0.1`、`firewall: false`），由 `meow-pc-fw.sh` 管理本机
  iptables nat `OUTPUT` 链。上游代理的 IPv4 地址会从运行时配置的
  `proxies[].server` 解析后逐条放行，避免 meow 连代理时又被抓回 tproxy。
  解析依次试 `getent` → 自带的 `meow-cfg resolve` → `nslookup`：OpenWrt / BusyBox /
  Android 没有 `getent` 也能拿到名单。个别域名解析不出来只跳过并告警（同一个系统
  解析器下它这次也连不上；如果 meow 用 `proxy-server-nameserver` 另行解析，那个节点
  仍可能打环——这种配置把节点写成 IP）；**一个上游都放行不了才不装规则**（`started`
  失败 → 宿主降成 `off`），因为那套 catch-all 必然把 meow 自己的出向也抓回来，表现
  就是所有节点测速失败、整机断网。整个名单的解析有 15 秒总预算
  （`MEOW_PC_RESOLVE_BUDGET`，单位秒，0 表示不解析），避免过期订阅里的死域名拖爆
  `started` 的 90 秒。配置里用 `proxy-providers` 的会直接拒绝本机 tun：provider 的
  节点在远端缓存里，放行名单核不全，宁可降成 `off` 也不装一套可能打环的规则。
  排查时跑 `payload/bin/meow.sh pc-bypass`：正常会逐行打印放行
  IP，失败会点名哪些地址解析不了。
- **两个都没有**：`prepare` 会报错并把代理类型降成 `off`，不会留下一个页面显示
  “运行中”、实际没接管流量的 `tun`。

停止/切换时：`stop` 先摘 `MEOW_PC`（`-D OUTPUT` + flush/delete，**不依赖 state**），
再按 `meow_tproxy_*` 前缀清掉 meow 崩溃/SIGKILL 留下的 nft 表；正常退出时 nft 表由
meow 自己删。下次 `start` 的 `prepare` 也会先清一遍，断电留下的规则不会带进新进程。

```yaml
# <插件目录>/config
tproxy-port: 7893      # 有 nft 时用；没有 nft 时插件会把它摘掉，改写成 listeners
routing-mark: 9527     # meow 自己出向的 SO_MARK，以及 iptables 的放行标记
```

- 进程要以 root 跑（nft/iptables 需要）。权限不够或内核没有 `nf_tables` 时，
  插件会自动走 iptables；两者都不可用才降成 `off`。
- 只劫持**本机 TCP**。UDP 不劫持；要全量接管 UDP/IPv6 用 `tun:`。
- TProxy 只把 IP 交给规则引擎，按域名分流要靠 `sniffer`：

  ```yaml
  sniffer:
    enable: true
    sniff:
      TLS: { ports: [443] }
      HTTP: { ports: [80] }
  ```

  要用 fake-ip 的话，meow **不会**替你劫持本机 `:53`：把 `dns.enhanced-mode`
  设成 `fake-ip`，再把系统 DNS 指到 `dns.listen`（模板是 `1053`，`off` / `pc` 下监听
  `127.0.0.1:1053`；不要用 `5353`——它通常被 avahi/mDNS 占着）。
- 验证：
  - 有 nft：`nft list tables | grep meow_tproxy` 有表。
  - 无 nft：`iptables -t nat -L MEOW_PC -n -v` 能看到 mark / 上游代理放行和
    `REDIRECT --to-ports 7893`。
  - 两种情况都用 `curl -sS https://example.com` 确认数据面。
- 切形态或停止时插件先撤规则再停进程；崩溃/强杀留下的规则会在下一次 `prepare`
  或 `stop` 清掉，不会一直把本机流量打到死端口。

### macOS

不需要 `meow-fw.sh`：meow 见到 `tproxy-port` 就自己装 pf（实验性，只拦 loopback），
退出时自己拆。插件会自动把 `tproxy-port` / `routing-mark` 写进 `config`，要换端口
就改 `config`。进程要以 root 跑（pf 需要）。

### Windows 11

Windows 上没有 nftables/pf，本机透明代理只有 **TUN（Wintun）** 一条路。页面上的
代理类型选 `tun`（也就是 `proxy-mode: pc`）就够了，插件每次 `start` 都把这几行写进
`config`（不用手填）：

```yaml
# <插件目录>/config —— 插件自动维护这几行
tun:
  enable: true
  auto-route: true
  dns-hijack: [any:53]
dns:
  enable: true
  enhanced-mode: fake-ip          # 必须成对：缺 fake-ip 时 meow 一条路由都不装
  fake-ip-range: 198.18.0.1/16
```

- 宿主进程要以管理员运行（Wintun 适配器要提权）。没提权时插件**不会去起** `pc` 形态：
  切换前先查一次权限，页面直接显示“没能切到 tun”和原因（用管理员重启 svcd，或
  `svcd install-service` 装成服务——服务是 LocalSystem，权限够）。
- 有权限但 TUN 仍建不起来时，meow 可能不退出、只在内存里把 `tun.enable` 回滚成 false；
  插件会等 `meow-tun*` 上的 fake-ip 网段路由（默认 `198.18.0.0/16`）真的出现（最多 10 秒），
  没出现就停掉它并降回 `off`，页面同样显示回退，不会谎报接管成功。
- 选 `off` 就把 `tun.enable` 关掉：不建 TUN 适配器、不动路由和 DNS，只有 `mixed-port` 能代理。
- `mixed-port` 以 `config` 里的为准，没写时插件补 `7890`。
- 订阅里带进来的 `tproxy-port` / `routing-mark` 会被删掉：那是 Linux nftables / pf 的路。
- `wintun.dll` 不用手动放：meow 会优先找 exe 旁边的，找不到就释放内置的一份。
- **`stop` / 异常退出后不会把电脑断网**：TUN 适配器是持久的，被强杀的 meow 来不及撤
  `auto-route` 装的路由和它改过的 DNS，两样都会把整机弄成“上不了网”。插件在 `stop`
  之后、以及每次 `start` 之前都会清 `meow-tun*` 上的路由，并把被改成 `127.0.0.1` / `::1`
  的网卡 DNS 恢复回去（`start` 前先存一份真实 DNS，恢复时先重置回 DHCP 再按备份写回）。
- 只捕获 fake-ip 网段（域名流量）；直连 IP 字面量不走 TUN，这是 meow 在 Windows
  上的既有边界（见 `vendor/meow-rs/docs/tun.md`）。
- 验证：`Get-NetRoute -InterfaceAlias 'meow-tun'` 能看到 `198.18.0.0/16`（或
  `config` 里自定义的 fake-ip 网段），`curl.exe -x http://127.0.0.1:7890 -I https://www.google.com` 能通。

### WSL2

Windows TUN 只接管 **Windows 自己的网络栈**。WSL2 是独立 VM，有自己的路由表和
TCP/IP 栈，WSL 里的 TCP 不会自动进入 Windows 的 `meow-tun`；即使 Windows 上
Google 正常，WSL 里仍然可能不通。WSL 里要用 meow，直接走 Windows 侧
`mixed-port` 是最稳的方式（meow 的 mixed-port 同时支持 HTTP CONNECT 和 SOCKS5，
默认监听 `0.0.0.0:7890`）：

```bash
# WSL2 mirrored 网络（Windows 11 的 networkingMode=mirrored）：
export http_proxy=http://127.0.0.1:7890
export https_proxy=$http_proxy
export all_proxy=socks5://127.0.0.1:7890
export no_proxy=localhost,127.0.0.1,::1,127.0.0.0/8,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16

curl -x http://127.0.0.1:7890 -I https://www.google.com
```

- mirrored 模式下 WSL 和 Windows 共用回环，`127.0.0.1:7890` 能到 Windows 侧
  监听 `0.0.0.0` 的 meow。已经实测 WSL 能连上 Windows 的 mixed-port。
- **NAT 模式**下 WSL 的 `127.0.0.1` 是 WSL 自己，不能直接用；把地址换成 WSL 的
  默认网关（通常就是 Windows 宿主）：
  `export http_proxy=http://$(ip route show default | awk '{print $3}'):7890`。
- 写进 `~/.bashrc` 或 `/etc/profile.d/meow-proxy.sh` 只对走环境变量的程序生效
  （curl / git / pip / npm 等）。WSL 里的浏览器或 systemd 服务要在它自己的设置里
  配代理；需要“整机透明”的话，应该在 WSL 里另外跑 Linux 侧 meow/TUN，而不是
  指望 Windows 的 `meow-tun` 接管 WSL 的协议栈。
- 如果 WSL 连不上 `7890`，先在 Windows 上确认 meow 的 mixed listener 是
  `0.0.0.0:7890`，再检查 Windows 防火墙是否放行 WSL 虚拟网卡。

## 网关形态（proxy-mode: router，仅 Linux）

设备本身是网关：插件按「先等监听、再挂规则 / 先撤规则、再停进程」的顺序管理
iptables nat 规则，进程意外退出也会撤规则（宁可直接连，也不留黑洞）。

`config` 里写这几行：

```yaml
# <插件目录>/config
tproxy-port: 7893
dns.listen: 0.0.0.0:1053     # LAN 的 DNS 劫持到这里（要和 meow-fw.sh 的 DNS_PORT 一致）
mixed-port: null             # 网关不需要 LAN 侧 HTTP/SOCKS
```

网口和 DNS 端口这两个可选项在 `state` 里（页面上选 `tproxy` 时由插件写 `proxy-mode: router`）：

```yaml
# <插件目录>/state
proxy-mode: router
lan-interface: br0           # 被劫持的 LAN 网口（缺省 br0）
dns-port: 1053               # 缺省 1053
```

插件会把 `dns.enable` / `dns.listen: 0.0.0.0:<dns-port>`、`tun: false` 写进 `config`，
没有 tproxy 入口时还会在 `listeners:` 下面补一条（`listen: 0.0.0.0`、`firewall: false`）。
剩下这几项留在 `config` 里按需写：

```yaml
# <插件目录>/config
ipv6: false                  # 规则只做 v4 REDIRECT；开 v6 会让 AAAA 绕过代理
mode: rule
allow-lan: true
bind-address: 0.0.0.0
external-controller: 0.0.0.0:9090
secret: "换成你自己的"

dns:
  enhanced-mode: fake-ip
  fake-ip-range: 198.18.0.1/16
  nameserver: [223.5.5.5, 119.29.29.29]
  fake-ip-filter: ["*.lan", "*.local"]
```

- **别配 `dns.fallback`**（还有配套的 `fallback-filter`）。它是给「没有代理、要按域名自己分流」
  的场景用的，而这台设备能拿到的 fallback 服务器通常就是 `dns.google` / `1.1.1.1` 的 DoH、
  `8.8.8.8` 的 DoT——国内一条都连不上。配上之后：`fallback-filter` 会把默认解析器给的境外
  答案判成「该走 fallback」，于是每条查询都等 fallback 超时，**5 秒后返回一条空答案**。实测
  同一份配置里 `www.google.com` 要 5009 ms 且 Answer 为空，删掉这段是 54 ms 且有答案。
  fake-ip + 代理的用法里域名是原样交给代理去解析的，本地解析只用来选路，不需要 fallback。
  1.3.11 / 1.3.12 的出厂模板带过这一段，升级到 1.3.13 起插件会在启动时自动删掉它（只删
  「dns.google + 1.1.1.1 的 DoH + 8.8.8.8 的 DoT」三条齐全的那种，用户自己配的 fallback
  一个字不动）。
- 顶层 `tproxy-port` 在 router 形态会被插件删掉：那是 `pc` 形态的托管入口，会和
  `listeners` 抢端口。
- `routing-mark` 省略时只是不装 SO_MARK 放行规则；`dns.listen` 绑 loopback 则直接启动失败。
- 规则内容（`meow-fw.sh up`）：
  1. `MEOW_DNS`：LAN 的 `:53` udp/tcp → `REDIRECT` 到 `dns.listen` 的端口；
  2. `MEOW_TPROXY`：命中 `routing-mark` → RETURN；保留网段 → RETURN；其余 TCP
     → `REDIRECT` 到 tproxy 端口；
  3. 两条 `PREROUTING -i <lan-interface>` 跳转，DNS 在 tproxy 之前。
- 为什么规则不用 meow 自带的：固件内核没有 nf_tables / nft；为什么不用
  `addrtype`：内核没编 `xt_ADDRTYPE`。所以这里用 iptables 写，语义与 meow
  内置的托管规则一致（见 `vendor/meow-rs/scripts/tproxy-gateway-linux.sh`）。

## 停止后上不了网（Windows）

两种残留，都来自“被强杀的进程来不及收拾”：

| 残留 | 症状 | 插件怎么处理 |
| --- | --- | --- |
| `meow-tun` 上的路由 | 有网卡、网页全超时 | `stop` 后 + 每次 `start` 前清掉 `meow-tun*` 的路由 |
| 网卡 DNS 被改成 `127.0.0.1` / `::1` | `ping 223.5.5.5` 通、打不开网页（解析失败） | `stop` 后 + 每次 `start` 前恢复（先重置回 DHCP，再按启动前存的备份写回） |

关机/任务管理器结束进程这类情况插件没有机会跑，下次 `plugin start meow` 会自愈；
已经卡住了想立刻救回来，管理员 PowerShell 里两条就够：

```powershell
foreach ($fam in 'IPv4','IPv6') {
  Get-DnsClientServerAddress -AddressFamily $fam |
    Where-Object { $_.ServerAddresses -and ($_.ServerAddresses -match '127\.0\.0\.1|::1') } |
    ForEach-Object { Set-DnsClientServerAddress -InterfaceAlias $_.InterfaceAlias -ResetServerAddresses }
}
Clear-DnsClientCache
```

（meow 的源码里这段逻辑是 `tun` 的 `DnsGuard`：设置时把所有网卡 DNS 改成 loopback，
正常退出时恢复；所以问题只出在强杀。）

## 调试

```bash
# Linux/macOS：只读配置，不动 meow 进程
sh <插件目录>/<版本>/payload/bin/meow.sh mode         # 打印解析出来的形态/端口/网口
sh <插件目录>/<版本>/payload/bin/meow.sh status       # 一行 JSON（running / mode / proxy / 端口）
sh <插件目录>/<版本>/payload/bin/meow.sh set-mode tun  # 和页面上的分段开关同一条路：写 config 再重启孩子
sh <插件目录>/<版本>/payload/bin/meow.sh fw status    # 看规则在不在
sh <插件目录>/<版本>/payload/bin/meow.sh fw down      # 手动撤规则

# Windows
powershell -NoProfile -ExecutionPolicy Bypass -File <插件目录>\<版本>\payload\bin\meow.ps1 mode
powershell -NoProfile -ExecutionPolicy Bypass -File <插件目录>\<版本>\payload\bin\meow.ps1 status
```

页面上的代理类型调的是插件能力 `mode`（不带参数读，带 `{"mode":"tun"}` 写）；
`svc call meow.mode` 拿到的是同一份 JSON。status / mode 里的 `proxy` 字段就是页面上的标签。

「网页要好几秒才出来、视频一直缓冲」先量一次解析，别猜：

```bash
# 在网关自己上问 meow 的解析器（端口以 config 里的 external-controller 为准）
time curl -s 'http://127.0.0.1:9090/dns/query?name=www.google.com&type=A'
```

毫秒级、`Answer` 里有 IP 就是正常；要是 5 秒上下、`Answer` 空着，就是配置里还有连不上的
`dns.fallback`（见上面「网关形态」那节）——删掉 `fallback:` 和 `fallback-filter:` 两段再
重启。国内域名（`www.baidu.com`）快、境外域名慢，基本就是这一个原因。

## 构建

### 本机打包（推荐）：docker 交叉编译，只出 windows + linux

宿主机的 rust/cmake/MSVC/libclang 全都不用装，WSL 里 docker 一个就够了：

```sh
sh tools/pack.sh                                 # windows-msvc + linux-gnu 两个 .spk
sh tools/pack.sh meow all                        # 除 mac 外全打（gnu + 三个 musl + windows，测试用）
sh tools/pack.sh meow linux                      # 只打 linux 四个
sh tools/pack.sh meow x86_64-unknown-linux-musl  # 单个平台
```

`all` / `linux` / `musl` 按 `.plugin.json` 里的 `platforms` 展开，mac 那两个会被跳过
（要 Xcode，只能在 mac 上编）。

**Linux 发哪个包**：`linux-gnu` 是在 bookworm 变体里链出来的（glibc 2.36，用到的符号最高
GLIBC_2.34；CI 上是 ubuntu-22.04 / 2.35），宿主机 glibc 比它老就还是跑不起来——loader
直接拒绝执行，报 `version 'GLIBC_2.34' not found` 这种（具体数字看编译机），插件日志里只
看得到“配置校验失败”。WSL 里的 Debian 12（2.36）够用，但 Debian 11（2.31）、Ubuntu
20.04（2.31）、多数路由器固件都得发 musl 包（静态，跟宿主 glibc 无关）：

```sh
sh tools/pack.sh meow x86_64-unknown-linux-musl
```

**gnu 和 musl 各管一头**：`.spk` 里的 `platform` 是打包器盖的章，装上时 svcd 要求它和
宿主自己的三元组一致（`plugin verify <spk>` 会打 `host match: yes/no`）。所以 gnu 编的
svcd 只吃 gnu 包，musl 编的 svcd 只吃 musl 包——两个包都要出，不是二选一。

musl 包要用**整份** musl 交叉工具链（musl.cc 那份，自带 musl 版 `libstdc++.a`）。镜像里的
`musl-gcc` 是 musl-tools 的 C 驱动，C++ 只能退到宿主机的 g++，那头是 glibc 的头和
libstdc++，链接期一定炸（`__isoc23_strtoull` / `fopen64` / `__libc_single_threaded`
未定义）。一次装好，之后连容器一起用（`/usr/soft` 挂进镜像）：

```sh
sh tools/cross/install.sh x86_64-unknown-linux-musl /usr/soft   # → /usr/soft/x86_64-linux-musl-cross
```

工具链装好了还是报 `fopen64` / `__isoc23_strtoull`（或者架构不对），是 BoringSSL 的 cmake
目录里留着上一次的宿主编译器和 `.o`。`build.sh` 现在把编译器用 `CACHE … FORCE` 写进工具链
文件（boring-sys 看到 `CMAKE_TOOLCHAIN_FILE` 就不再自己给编译器，只能由这里给全），重跑会
自己改过来；保险起见先删掉旧目录：

```sh
rm -rf ${SVCD_BUILD_WORKSPACE:-/usr/soft/build_workspace}/meow/target/x86_64-unknown-linux-musl/release/build/{boring-sys,quiche}-*
```

插件启动时会先跑一次 `meow -t` 校验配置；这一步失败时它会把自己（meow）的原话打出来，
并且区分“配置不对”和“二进制在这台机器上跑不起来”，别一律当成配置问题去改。

`tools/pack.sh` 会检查 docker / plugin-tools / 宿主的 `plugin`，缺 plugin-tools 就在容器里
现编；然后逐平台 `SVCD_DOCKER=1 plugin-tools build --platform …`（`build.sh` 把编译丢进
`tools/docker` 的 `rust-cross` 镜像：clang+llvm、nasm、musl-tools、rustup 1.98.1、
cargo-xwin + 预下载的 MSVC CRT/SDK），最后把 `.spk` 拷到仓库的 `dist/`。
细节、挂载和国内加速见 `tools/docker/README.md`。

只想编一个二进制：

```sh
SVCD_DOCKER=1 sh build.sh meow 1.3.0 x86_64-pc-windows-msvc   # → out/meow.exe
sh tools/docker/run.sh -w plugins/meow -n meow -- cargo build --release --target <triple>
```

### 手工构建

```bash
plugin-tools build --platform x86_64-unknown-linux-gnu
plugin-tools check dist/meow-1.3.0-x86_64-unknown-linux-gnu.spk
```

Rust 1.98.1（vendor 里的 `rust-toolchain.toml`）和 cmake/C++ 是构建依赖；
BoringSSL 由 meow-rs 自己静态链接。构建只产出一个二进制（meow 内核），入口是
`payload/bin/` 里的两个脚本。

本机构建要满足三件事，缺哪件 `build.sh` 都会先说清楚再退出：

| 要的东西 | 说明 |
| --- | --- |
| 目标装到 pin 的工具链上 | `rustup target add --toolchain 1.98.1-<本机三元组> <目标>`。装到默认工具链不算数——`rust-toolchain.toml` 把版本固定在 1.98.1 |
| cmake | BoringSSL 用它构建；Windows 上 `scoop install cmake`，Linux 上 `apt install cmake` |
| 交叉 C 工具链 | musl 目标需要（`X86_64_MUSL_CROSS` / `AARCH64_CROSS` / `CROSS_PREFIX`）；`build.sh` 会探测 `/usr/soft/*-cross`、`/usr/local/x86_64-linux-musl-cross`、`/d/soft/x86_64-linux-musl`，找不到就报错。只找到 `musl-gcc` 时也能配起来，但 BoringSSL 一定链不上——装整份：`sh tools/cross/install.sh <triple> /usr/soft` |

`build.sh` 会先写一份 CMake 工具链文件把 `BUILD_TESTING` 关掉：BoringSSL 缺省会把
google benchmark 一起配进来，而它的特性探测在 Windows 上很容易失败（
`Failed to determine the source files for the regular expression backend`），交叉编译时
也会卡在它的 `find_package(Threads)`。我们只要 libcrypto/libssl。

只打本机那一个平台：`plugin-tools build --platform <本机三元组>`。不带 `--platform`
会按 `.plugin.json` 的 7 个平台逐个交叉编译，本机通常编不了 darwin，交叉 musl 也要上面
那套工具链。

发布流水线按 `.plugin.json` 的 7 个平台构建；Linux musl 三个目标用
musl cross 工具链编译 BoringSSL，Windows 目标在 windows runner 上编译
（`wintun.dll` 由 meow 在编译期取回并内嵌），macOS 目标用宿主 Xcode 工具链。
build.json 的命令是 `sh build.sh`，所以 Windows runner 上 CI 会先把 Git 的
`bin` / `usr/bin` 加进 PATH。

发布 job 打 tar 的不是 `package/`，而是 `--stage` 指的那个目录（`dist/stage`）：
Windows 那份合并过的清单得先进包，签名 job 重新 bundle 时才有 `meow.ps1`。

本地在 Windows 上构建时，打包器的 stale-twin 逻辑会顺手删掉
`package/payload/bin/meow`（它现在是构建产物，不再进仓库），换个平台重编就回来了。

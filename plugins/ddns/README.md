# ddns

把本机公网 IP 同步到 DNS 记录。从 [lvillis/ddns-rs](https://github.com/lvillis/ddns-rs)
迁到 svcd 插件形态：**配置格式原样保留（`ddns.toml`），dashboard 与所有为它服务的组件删掉**。

不开端口、不带页面（`ui.type = headerless`），页面/端口归宿主；插件只做三件事：按 cron
探测公网 IP、把变化写进 Cloudflare 或阿里云的记录、把状态暴露成两个能力。

## 和 ddns-rs 的差别

| ddns-rs | 这里 |
|---|---|
| axum dashboard、JWT、登录、`[http]` 配置段 | 全删（宿主独占端口，且没有页面） |
| tokio + reqwest + async-trait | 全删，改同步 + `ureq`（rustls，无 OpenSSL） |
| `tokio-cron-scheduler` + 并发信号量 | 删，一个工作线程 + `cron` 表达式 + `Cancel` |
| `[scheduler] concurrency` | 删，更新按 provider 顺序执行 |
| `[[detect]] kind = "interface"` | 保留并重写：`if-addrs`，Windows/Linux 都能用，见下面「IPv6」 |
| `once_cell` / `validator` / `thiserror` / `parking_lot` | 删，用 `std` 和普通 `Result<_, String>` |
| 单一探测结果喂给所有 provider | 按 `A` / `AAAA` 分族探测，`family` 可选 |
| 更新记录用 `PUT` + `proxied: false` | 用 `PATCH`，不动记录上已有的橙云设置 |
| 阿里云 `DescribeDomainInfo` 取 `DomainId` | 删，那个 id 从没被用过；`DescribeSubDomainRecords` 已能验证 zone |
| 阿里云 endpoint `aliyun.aliyuncs.com` | 改文档里的 `alidns.aliyuncs.com` |

## 配置

活动配置是宿主插件目录下的 `config` 这个文件（`<data>/plugins/ddns/config`），
由 `plugin editconfig ddns` 读写；包里的 `config/ddns.toml` 只是安装时复制过去的模板。
插件按这个顺序找它：

1. `$SVCD_CONFIG`（宿主只在 config-check 时导出，正常运行时没有）
2. `<插件目录>/config`
3. `<插件目录>/config/ddns.toml`（老布局）

找不到也不退出：打一条带路径的日志，每 60 秒重试一次——所以你建完文件不用重启插件。

```toml
[scheduler]
cron = "0 */5 * * * *"        # 六段 cron，缺省只跑一次

[[detect]]
priority = 10
kind     = "http"
url      = "https://ipinfo.io/ip"
family   = "v4"               # 可选：v4 / v6，不写表示都适用

[[provider]]
kind        = "cloudflare"
zone        = "example.com"
record      = "home"          # 根域名写 "@"
record_type = "A"
ttl         = 0               # 0 = Cloudflare 的 automatic
token       = "${CF_TOKEN}"

[[provider]]
kind          = "aliyun"
zone          = "example.net"
record        = "office"
record_type   = "AAAA"
ttl           = 600           # 阿里云下限 600
access_key    = "${ALI_KEY}"
access_secret = "${ALI_SEC}"
```

`${VAR}` 在读配置时替换成环境变量；变量不存在时**保留原样**，这样报错里还能看见 `${CF_TOKEN}`。

改配置不需要重启：每个周期前比对 mtime，变了就重建 provider（缓存的 zone/record id 会丢一次）。
配置读失败时保留上一份继续跑，每 60 秒重试。

## IPv6：地址在网卡上，出口可能没有

`api64.ipify.org` 这类服务只能在你**真的用 IPv6 连它**时才回 v6 地址。很多家宽/路由器
的情况是：网卡上有全球 v6（`240e:…`），但 v6 出网被挡或者根本没路由——这时 HTTP 探测
必然超时，而地址其实一直躺在网卡上。

用 interface 探测：

```toml
[[detect]]
priority = 5
kind     = "interface"
family   = "v6"
# iface  = "以太网"     # 可选，大小写不敏感的子串
```

规则：只发布全球地址，私网 / 回环 / 链路本地（fe80::）/ ULA（fc00::/7）/ CGNAT（100.64/10）
一律跳过；有多条时按系统顺序取第一条（Windows 先列稳定地址、后列隐私临时地址），
其余的会打进日志。

⚠️ 这不等于 v6 就通了：地址发到 DNS 上了，外面能不能连进来是另一回事。v6 出口确实不通的话，
那条 AAAA 记录只会指向一个外部访问不到的地址，不如把 provider 的 `record_type` 改成 `A`。

## 多条记录、根记录、泛解析

一个 `[[provider]]` 块可以带一组名字，凭证只写一次：

```toml
[[provider]]
kind        = "cloudflare"
zone        = "example.com"
records     = ["@", "home", "*.dev"]   # 等价于三条独立记录
record_type = "A"
token       = "${CF_TOKEN}"
```

- `"@"`（或留空）是根记录：Cloudflare 那里名字就是 `example.com`，阿里云那里 `RR=@`。
- `"*"` 是泛解析，只覆盖 `*.example.com` 这一条，**不包含**根记录，两者要各写一条。
- 多级子域整串写进名字里，比如 `"office.dns"` → `office.dns.example.com`。
- 给了 `records` 就忽略 `record`；只写 `record` 的老配置照旧。
- 每个名字是一条独立的 provider：各自缓存 zone/record id，状态里也各占一行
  （设了 `alias` 就是 `alias:名字`）。

## 能力

| 能力 | 说明 |
|---|---|
| `status` | 最近一轮的 IP、下次执行时间、每个 provider 的成败与错误（JSON） |
| `update_now` | 排队一次立即更新；`status` 看结果 |

`update_now` 只置一个标志就返回，不会让协议工作线程陪着等 HTTP：一轮更新最坏情况是
`3 次尝试 × (5s + 10s)` 每条记录。

每一轮都会**重新向云端读一次**记录，不缓存 RecordId，也不拿内存里的“上次结果”当依据：
记录在控制台被删掉、被改值、被换成 CNAME，下一轮就会发现并处理。值已经对得上时只读不写
（阿里云把“更新成同一个值”当重复，Cloudflare 少一次 PATCH）。

代价是每轮每条记录一次读请求，频率等于 `cron`。

## 平台

七个目标全在 `.plugin.json` 里，`plugin-tools units` 会给出七个包：

| 目标 | 说明 |
|---|---|
| `x86_64-unknown-linux-musl` | 主力，静态链接 |
| `aarch64-unknown-linux-musl` | 64 位 ARM（多数路由器/开发板） |
| `armv7-unknown-linux-musleabihf` | 32 位 ARM（老路由器） |
| `x86_64-unknown-linux-gnu` | glibc 发行版 |
| `x86_64-pc-windows-msvc` | Windows |
| `x86_64-apple-darwin` | Intel Mac |
| `aarch64-apple-darwin` | Apple Silicon |

交叉编的麻烦在 `ring`（rustls 的密码学后端）里有 C 和汇编：只 `rustup target add`
不够，C 那一半必须用目标平台的 cc。这件事统一交给 [build.sh](build.sh) →
`tools/cross-env.sh`；宿主机工具链不全就 `SVCD_DOCKER=1` 丢给容器。CI 里
`tools/cross/install.sh` 装好 musl 工具链后直接跑 `plugin-tools build`。



## 构建 / 测试

```bash
cargo test                        # 25 个单测：签名、cron、配置、能力清单一致性
cargo build --release

# 七个包一次出（要齐七套工具链）：
../../tools/cli/target/debug/plugin-tools build

# 只出一个平台：
../../tools/cli/target/debug/plugin-tools build --platform x86_64-unknown-linux-musl
SVCD_DOCKER=1 ../../tools/cli/target/debug/plugin-tools build   # 工具链不全时丢给容器

python scripts/smoke.py target/debug/ddns.exe   # 走一遍协议：ping → status → update_now → shutdown
```

`plugin-tools build` 调 `plugin bundle`（宿主 CLI），所以要么 PATH 里有 `plugin`，
要么 `SVCD_PLUGIN_BIN=<path>` 指过去 —— 本机那份是 `C:\Program Files\svcd\svcd.exe`
改名的 `plugin.exe`。

实际验证过：`x86_64-pc-windows-msvc`（1.8 MB）和 `x86_64-unknown-linux-musl`
（静态 2.1 MB，走本机 musl 工具链交叉编）。另外五个要各自的工具链/SDK，交给 CI。

`scripts/smoke.py` 会往 `ipinfo.io` 发真实请求、往 Cloudflare 发一个假 token，用来确认
协议、探测、错误上抛和重试退避都活着；它不需要任何真实凭据。它会跑 35 秒左右。

## 已知限制

- 没有页面：改配置就是编辑 `ddns.toml`，然后等热加载或重启插件。
- 更新是顺序的：一条记录失败会拖慢同轮后面的记录（也就这一次）。
- 阿里云只实现 RPC v1 HMAC-SHA1 签名；没有走 ACS3。
- Cloudflare 只有一个 zone 的查询，同名多 zone 时取第一个。

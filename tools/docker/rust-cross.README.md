# rust-cross — Rust 交叉编译镜像

一个镜像里装好 Linux（gnu / musl，x86_64 / armv7 / aarch64）和 Windows（msvc）要用的
C 侧工具链，Rust 工具链从宿主机挂进来。macOS 目标不在镜像里——那边要 Xcode，只能在
macOS 上编。

镜像已经发在 GHCR，public，直接拉：

```sh
docker pull ghcr.io/webxxxxx/rust-cross:1.98.1           # trixie
docker pull ghcr.io/webxxxxx/rust-cross:1.98.1-bookworm  # bookworm
```

（这份也适合直接贴到 GHCR 的包页面：Packages → rust-cross → Edit details。）

只有 `linux/amd64`（在 ubuntu runner 上 buildx 出的）。Apple Silicon 上要
`--platform linux/amd64`，走 Rosetta/QEMU，能用但慢。

## 两个 tag，为什么不是两个镜像

同一个 Dockerfile，只换 `BASE_IMAGE`。区别在 glibc 和 clang：

| tag | 底子 | glibc / clang | 用来编 |
|---|---|---|---|
| `1.98.1` | debian **trixie** | 2.41 / 19 | 三个 musl 目标、`x86_64-pc-windows-msvc` |
| `1.98.1-bookworm` | debian **bookworm** | 2.36 / 14 | `x86_64-unknown-linux-gnu` |

两条约束是相反的：

- 动态链接的产物会把「我要 GLIBC_2.38 的符号」刻进 ELF 的 `.gnu.version_r`。trixie 编出来
  的 gnu 二进制在 Debian 12 / Ubuntu 22.04 上直接 `version 'GLIBC_2.38' not found`。
  所以 gnu 目标必须用老底子。musl 是 static-pie，跟宿主 glibc 无关，留在 trixie。
- `cargo-xwin` 拉下来的 MSVC STL 要求 Clang ≥ 19，bookworm 只有 14，所以 windows 目标
  也只能 trixie。

`latest` 指向 trixie 那份。

## 里面有什么

clang / llvm / libclang（bindgen 用）、lld、nasm（BoringSSL 的 x86_64 Windows 汇编）、
musl-tools、cmake、ninja、perl、build-essential、pkg-config、git、curl、xz-utils、
unzip、python3、file、ca-certificates。

**没有**：

- **Rust 工具链**。版本由各仓库的 `rust-toolchain.toml` 决定，塞进镜像只会过期；
  `~/.rustup` 和 `~/.cargo/bin` 挂进去就好，`rustup target add` 也只在宿主机做一次。
- **MSVC SDK**。第一次 `cargo xwin build` 时 cargo-xwin 自己下到 `XWIN_CACHE_DIR`
  （约 1.1 GB），之后复用。
- **musl / arm 的交叉 gcc**（除了 x86_64 的 `musl-gcc`，它是 musl-tools 带的，只能编纯 C）。
  aarch64 / armv7 那份要自己装，然后把目录挂进去、给 cargo 指定链接器——见下面「交叉目标」。

镜像不带 ENTRYPOINT/CMD 语义，跑什么命令自己给。

## docker run

最小例子：在仓库根编一个 x86_64 gnu 的 release（这个目标不用额外的交叉工具链，镜像里的
gcc 就够）：

```sh
docker run --rm \
  --user "$(id -u):$(id -g)" \
  -e HOME=/tmp \
  -w /work \
  -v "$PWD:/work" \
  -v "$HOME/.rustup:/rustup" \
  -v "$HOME/.cargo/bin:/rustbin:ro" \
  -v "$HOME/.cache/rust-cross/cargo:/cargo" \
  -v "$HOME/.cache/rust-cross/target:/target" \
  -e PATH=/rustbin:/usr/local/bin:/usr/bin:/bin \
  -e RUSTUP_HOME=/rustup \
  -e CARGO_HOME=/cargo \
  -e CARGO_TARGET_DIR=/target \
  ghcr.io/webxxxxx/rust-cross:1.98.1-bookworm \
  cargo build --release
```

每个挂载都有原因，缺一个就编不动：

| 挂载 / 变量 | 为什么 |
|---|---|
| `-v "$PWD:/work"`、`-w /work` | 源码；产物想直接落在仓库里就再挂 target 回 `<仓库>/target` |
| `-v ~/.rustup:/rustup` + `RUSTUP_HOME=/rustup` | 容器里没有 rustc，全从这儿来；目标也要在宿主机 `rustup target add` 过 |
| `-v ~/.cargo/bin:/rustbin:ro` + `PATH` 里带 `/rustbin` | cargo / rustup / cargo-xwin 的入口 |
| `CARGO_HOME`、`CARGO_TARGET_DIR` | registry 缓存和 target 放容器外，第二次编快，也省得每次从头下 crate |
| `--user "$(id -u):$(id -g)"`、`HOME=/tmp` | 产物归你自己，不在仓库里留 root 的文件 |

`~/.cache/rust-cross/...` 只是举例，指到哪都行（WSL 里别指 `/mnt/d`，drvfs 又慢又容易把
内存吃光）；目录不存在时 docker 会建成 root 的，先 `mkdir -p` 再挂。

## 交叉目标

musl 和 windows 各有一条路：

```sh
# aarch64 musl：CC / AR / 链接器都得指到 musl 交叉工具链
docker run --rm ... \
  -v /opt/aarch64-linux-musl-cross:/cross:ro \
  -e PATH=/cross/bin:/rustbin:/usr/local/bin:/usr/bin:/bin \
  -e CC_aarch64_unknown_linux_musl=aarch64-linux-musl-gcc \
  -e CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=aarch64-linux-musl-gcc \
  ghcr.io/webxxxxx/rust-cross:1.98.1 \
  cargo build --release --target aarch64-unknown-linux-musl

# windows msvc：cargo-xwin，不是 cargo
docker run --rm ... \
  -v "$HOME/.cache/rust-cross/xwin:/xwin" \
  -e XWIN_CACHE_DIR=/xwin \
  -e XWIN_ACCEPT_LICENSE=1 \
  ghcr.io/webxxxxx/rust-cross:1.98.1 \
  cargo xwin build --release --target x86_64-pc-windows-msvc
```

这套环境变量不用自己拼：仓库里的 `tools/cross-env.sh` 是三元组到 C 工具链的唯一一张表，
`svcd_cross_apply <triple>` 一次配好（该仓库的 `docker-build.sh` 已经在容器里 source 它）。

## 常见坑

| 现象 | 原因 |
|---|---|
| `version 'GLIBC_2.38' not found` | 用 trixie 编了 gnu 目标。gnu 一律用 `-bookworm` |
| `linker 'cc' not found` | 容器里没有给该目标的 cc。musl / arm 目标要装交叉工具链并指定链接器 |
| `failed to parse rlib '…': Unsupported archive identifier` | 上次编译被 OOM / 强杀，`target/` 里留下全零的 rlib，cargo 以为编好了。删掉重编 |
| 编到一半整个虚拟机重启 | 容器没设内存上限。`--memory 6g`，或把 `CARGO_BUILD_JOBS` 调小 |
| `Cargo.toml` 找不到 | `-w` 指错；挂的是 `/work`，容器里要在项目根里跑 |

## 自己构建

镜像只有编译依赖，构建一次几分钟，之后除非改 Dockerfile 都不用重建：

```sh
# 两个变体
docker build -f tools/docker/rust-cross.Dockerfile -t rust-cross:1.98.1 tools/docker
docker build -f tools/docker/rust-cross.Dockerfile \
    --build-arg BASE_IMAGE=debian:bookworm-slim -t rust-cross:1.98.1-bookworm tools/docker
```

`tools/docker/image.sh` 会按目标自动挑变体、缺了现建（本地没有时先试着拉发布过的那份）。
apt 走阿里云，换 `--build-arg APT_MIRROR=mirrors.tuna.tsinghua.edu.cn`。

镜像的源码就在本仓库：`tools/docker/rust-cross.Dockerfile`，版本号是
`tools/docker/image.sh` 里的 `SVCD_CROSS_TAG`；改了要走
`tools/docker/publish.sh` 或 `docker-image` workflow 重新发布。

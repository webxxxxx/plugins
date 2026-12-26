# store-ui — 插件商店界面

`kind=plugin` 的界面包：原有的商店页面（`payload/web/`）加一个很薄的宿主侧代理。页面仍然调用自己的 `/rpc`（`search` / `detail` / `changelog` / `refresh` / `download` / `download_status` / `download_cancel` / `sync` 等），代理用 `svcd.call` 把这些能力原样转给宿主托管的 [`store`](../store) core 包。

工具栏刷新按钮后的「更多」菜单带「同步」入口：进入同步模式后列表切到远程目录并显示多选框，列表右上「开始同步」把选中的包下载并写入本地 catalog 目录（`packages/`、`index.json`、`details/`、`changelog/`）。

## 为什么是代理

- 网络、缓存与下载只在 core 里跑一份；界面不拥有第二份目录缓存，也不直连远端。
- 页面只调自己的插件能力，不能直接调 core；代理的票据由宿主在 spawn 时发（`SVCD_PLUGIN_TOKEN`），由插件通过宿主 `svcd.call` 桥转发（插件不能直连彼此，也不能调自己；ADR-0050）。
- core 缺失/未运行时，页面收到可读错误（「系统组件 store 未安装或未运行」），控制台仍可用宿主面安装 core。

## 安装

`store` core 由宿主发布包的 `core/` 带出（或设置 → 系统组件安装）；`store-ui` 是普通插件，从「可安装」装即可。没装 core 时界面能打开，但搜索/下载会提示缺组件。

## 开发

```sh
cargo test          # capability/manifest drift 与结果投影
sh build.sh store-ui "$(python -c 'import json;print(json.load(open("package/manifest.json"))["version"])')" x86_64-pc-windows-msvc
```

打包根是 `package/`；`payload/web/` 是原商店页，改动走 `plugin-tools sync` 同步 SDK 的 `plugin-ui.mjs`。

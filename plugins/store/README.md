# store — 插件商店后端

宿主托管的 **core 包**（`kind: "core"`）：商店页与控制台共用的检索、详情、更新日志与下载后端。它没有界面；界面在 [`store-ui`](../store-ui)（kind=plugin），两者通过宿主的 `svcd.call` 桥连接。

## 能力

| 能力 | 作用 |
|---|---|
| `search` | `kind=plugin` 分页/搜索插件目录（可按 category 筛选）；`kind=release` + `name=svcd` 取发布清单；`kind=core` 取宿主托管的 core 包目录 |
| `detail` | 抓取插件 `detailUrl` 的 Markdown 并缓存 |
| `changelog` | 按插件 id / `kind=core` 读更新日志；目录源按配置在 GitHub/Gitee/Qiniu 间回落 |
| `refresh` | 立即刷新目录缓存 |
| `download` | 把包或发布资产下载到 host temp；插件包返回下载 job |
| `download_status` / `download_cancel` | 查询/取消插件包下载 job |

## 配置

`config/config.json` 里的目录源、镜像基址、只读 token 等留在本包；控制台「设置 → 系统组件」提供配置表单与升级入口。安装/升级走宿主 core install job（`domain: "core"`），不接受启停/卸载。

## 与旧 `plugin-store` 的关系

`store` 是 `plugin-store` 的后端半边，版本线从 `0.2.0` 重新开始；界面半边是 [`store-ui`](../store-ui)。旧的 `plugin-store` 不再作为单独发布的 UI 包维护，两个仓库同时发版。

## 开发

```sh
cargo test
sh build.sh store "$(python -c 'import json;print(json.load(open("package/manifest.json"))["version"])')" x86_64-pc-windows-msvc
```

打包根是 `package/`；`payload/web` 不属于本包，界面资源在 `store-ui`。

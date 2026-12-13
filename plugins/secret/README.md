# secret · 本地加密的分组密钥

把一组组凭据放在本地一个文件里，值用 **AES-256-GCM** 加密；flow / 其他能力按 id 取用，
`secret.get("ds").url` 就是那组的 `ds.url`。

- 每组一个 `id` 和一段描述；
- 一行一个配置项：`ds.key=…`、`ds.url=…`、`intern.key=…`；
- 文件里只有密文，明文只在 `get` 的返回里出现；
- 主密钥在**插件设置的「主密钥」字段**里配（界面遮挡），或者留空用环境变量
  `SVCD_SECRET_KEY`。

## 文件长什么样

默认 `<插件>/data/secrets.env`（`file` 可以改成别的相对路径或绝对路径）：

```text
# svcd secret store v1：值都是 AES-256-GCM 加密的，手改会让那一行失效；
# 用 secret.set 写，一行一个 <组>.<项>=v1:<base64>。
ds.desc=v1:p6Fk…
ds.key=v1:q3Xb…
ds.url=v1:Zk9a…
intern.key=v1:9tYc…
intern.url=v1:2mQd…
```

- 点号前是**组 id**，后是**项名**；组 id 只允许字母、数字、`_`、`-`（≤64）；
- 项名允许字母、数字、`_`、`.`、`-`，但 `id` / `desc` / `description` 是保留字；
- 一组的描述存在 `ds.desc` 里（同样加密），`get` 时单独取成 `description`；
- 明文手写一行 `ds.key=sk-xxx` 会被拒绝（`不是本插件写的格式`）——必须走 `set`。

## 主密钥

- 配置字段 `master_key`；留空回退 `SVCD_SECRET_KEY`；两处都没有时 `get` / `set` / `list`
  会报错并点名这两个位置（`delete` 不需要）。
- 换钥匙后**旧密文全部解不开**（GCM 校验失败会明确说「主密钥可能不对」），要换就先
  `get` 出来、换钥匙、再 `set` 回去。
- 密钥派生：`SHA-256("svcd-secret-v1:" + master_key)` → 32 字节 AES key；每个值随机 12 字节
  nonce，密文格式 `v1:<base64(nonce||ciphertext||tag)>`。

## 能力

### `secret.get`

```json
{ "id": "ds" }
```

```json
{
  "id": "ds",
  "description": "DeepSeek 官方",
  "items": { "key": "sk-…", "url": "https://api.deepseek.com/v1" },
  "key": "sk-…",
  "url": "https://api.deepseek.com/v1"
}
```

配置项既在 `items` 里、也平铺在顶层（`id` / `description` 是结构字段，所以项名不能叫它们），
flow 里两种写法都行：

```json
{ "url": { "$from": "/nodes/s/out/url" } }
{ "url": { "$from": "/nodes/s/out/items/url" } }
```

### `secret.list`

```json
{ "groups": [
  { "id": "ds", "description": "DeepSeek 官方", "keys": ["key", "url"] },
  { "id": "intern", "description": null, "keys": ["key", "url"] }
] }
```

只给项名，**不给值**；没有组时不要求主密钥。

### `secret.set`

```json
{
  "id": "ds",
  "description": "DeepSeek 官方",
  "items": { "url": "https://api.deepseek.com/v1", "key": "sk-…" },
  "replace": false
}
```

默认合并（同名项覆盖、其它保留）；`replace: true` 整组替换。值必须是字符串。返回
`{id, description, keys, count}`。

### `secret.delete`

```json
{ "id": "ds" }
```

返回 `{id, removed}`。删不需要主密钥。

## flow 里的用法

```json
{
  "id": "creds",
  "kind": "task",
  "uses": "secret.get@0",
  "in": { "id": "ds" }
}
```

下游这样拿：`{"$from": "/nodes/creds/out/url"}`、`{"$from": "/nodes/creds/out/key"}`。
配合内置 `url.post` 的 `headers`，就能把 `Authorization` 从 secret 里取出来再发出去：

```json
{
  "id": "ask",
  "uses": "url.post@0",
  "in": {
    "url": {"$from": "/nodes/creds/out/url"},
    "headers": {"Authorization": {"$concat": ["Bearer ", {"$from": "/nodes/creds/out/key"}]}},
    "body": "…"
  }
}
```

## 安全边界

- 文件里只有密文；**明文只出现在能力返回和进程内存里**，不写日志（`status` 只有组数）。
- 文件写盘是原子的（`.env.tmp` → rename），Unix 下模式 `0600`。
- 主密钥本身不落盘在本插件里——它存在宿主的插件配置（`data/plugins/secret/config`）；
  宿主的配置文件权限和备份策略决定它的安全等级，别把配置目录同步到公开仓库。
- 能力没有鉴权层：任何能调用宿主能力的调用方都能 `get`。按 id 分组只是归类，不是权限隔离。

## 开发

```sh
cd plugins/secret
cargo test          # crypto 往返、文件格式、合并/替换、保留字、错误钥匙
cargo fmt && cargo clippy --all-targets
```

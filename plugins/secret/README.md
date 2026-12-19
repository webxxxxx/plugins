# secret · 本地加密的分组密钥（系统组件）

宿主托管的 **core 包**（`kind: core`、`modes: ["tool"]`）：装进 `data/cores/secret`，
只在「设置 → 系统组件」里看到与升级，不进插件列表；没有常驻进程，每次调用起一个短命进程。

- **配置页就是编辑器**：加分组（每组一个 `id`、一段描述、任意多个配置项）；
- 保存时把明文值用 **AES-256-GCM** 加密写进 vault 文件，配置里的值改写成 `********`，
  所以落盘的配置里没有明文；
- 主密钥从配置页指定的**文件**读（留空则用组件数据目录下的 `master.key`，不存在时自动生成）；
- `openai` / `mcp` 的配置里用 `${secret:组.项}` 取值；其他流程用 `secret.get` 能力取。

## 配置页

```json
{
  "key_file": "",
  "vault_file": "",
  "groups": [
    {
      "id": "ds",
      "description": "DeepSeek 官方",
      "items": [
        { "key": "url", "value": "https://api.deepseek.com/v1" },
        { "key": "key", "value": "sk-…" }
      ]
    }
  ]
}
```

| 键 | 规则 |
| --- | --- |
| `key_file` | 主密钥文件；留空 = `<组件>/data/master.key`。相对路径从 `<组件>/data` 解析。文件里就是钥匙本身（生成时是 32 字节 hex），**别提交、别同步**。 |
| `vault_file` | 密文文件；留空 = `<组件>/data/secrets.env`。 |
| `groups[].id` | 组 id，`[A-Za-z0-9_-]{1,64}`，不重复。 |
| `groups[].description` | 可空；存在 vault 的 `<组>.desc` 里（也加密）。 |
| `groups[].items[].key` | 项名，`[A-Za-z0-9_.-]{1,64}`；`id` / `desc` / `description` 保留。 |
| `groups[].items[].value` | 填明文 → 保存时加密；保持 `********` 或留空 → 沿用已保存的值。 |

**保存时发生什么**：宿主用候选配置跑 `secret --check-config`，它校验形状 → 把明文加密进
vault（配置页里删掉的组/项同时从 vault 删掉）→ 把候选里的值全改成 `********` → 退出 0 →
宿主把改写后的候选落盘。所以你在页面上看到的是 `********`，明文只在 vault 的密文里。

## 文件

`secrets.env`：

```text
# svcd secret store v1：值都是 AES-256-GCM 加密的，手改会让那一行失效；
ds.desc=v1:…
ds.key=v1:…
ds.url=v1:…
intern.key=v1:…
intern.url=v1:…
```

值 = `v1:<base64(nonce‖ciphertext‖tag)>`；主密钥派生 `SHA-256("svcd-secret-v1:" + 主密钥文件内容)`。
组件还会在 `data/locations.json` 写下 vault/key 的实际路径，供其他组件找。

## 能力（只读两个）

| 能力 | 说明 |
| --- | --- |
| `secret.get {id}` | 解密整组：`{id, description, items:{…}}`，配置项同时平铺在顶层（`secret.get("ds").url`）。 |
| `secret.list` | 所有组的 id、描述、项名；不返回值。 |

## 在别的组件里用

`openai`（0.3.2+）和 `mcp`（0.1.4+）会在加载配置时把字符串里的 `${secret:组.项}` 换成明文：

```json
{ "api_key": "${secret:intern.key}", "base_url": "https://discovery-api.intern-ai.org.cn/v1" }
```

```json
{ "servers": [{ "name": "x", "transport": "http", "url": "https://…",
                "headers": { "Authorization": "Bearer ${secret:intern.key}" } }] }
```

- 找不到组/项时**整次调用失败**并点名 `组.项`（不会静默发空 key）；
- `--check-config` 在 `env_clear` 下跑、拿不到组件目录，所以它**不展开**表达式，只校验形状；
- 路径找法：从 `SVCD_PLUGIN_DIR` 推 secret 组件目录——普通插件 `<data>/plugins/<id>` 和核心组件 `<data>/cores/<id>` 都指向 `<data>/cores/secret`，并兼容旧的 `<data>/plugins/secret`；
  也接受 `SVCD_SECRET_VAULT` / `SVCD_SECRET_KEY_FILE` 覆盖（测试/排查用）。

flow 里也可以直接取：

```json
{ "id": "creds", "uses": "secret.get@0", "in": { "id": "ds" } }
```

## 安全边界

- 配置、vault 里都只有密文；明文只出现在能力返回、表达式展开后的内存里。
- vault / 主密钥按 0600 写（Unix），写入是 `.tmp` + rename。
- 换主密钥 = 旧 vault 全部解不开，没有自动迁移：换之前把值 `get` 出来，换完再在配置页重填。
- 能力没有鉴权层：能调用宿主能力的调用方都能 `get`。分组是归类，不是权限隔离。

## 开发

```sh
cd sdk/secret && cargo test    # 加解密、文件格式、表达式展开、retain
cd plugins/secret && cargo test
```

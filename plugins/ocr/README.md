# OCR

本地 OCR 插件：用 [`oar-ocr`](https://github.com/GreatV/oar-ocr) 的 Indra 管线，把图片或 PDF 识别成文本、Markdown，或带行框和版面块的 JSON。识别在本机 CPU 上完成，不需要 Python、GPU 或外部服务。

PDF 不是另做一套：每一页先用纯 Rust 光栅化器 [`hayro`](https://github.com/LaurenzV/hayro) 渲染成位图（不需要 pdfium/mupdf 的二进制），再按图片走同一条识别路径。扫描件 PDF 因此可以直接交给 `ocr.ocr`；`anydoc` 插件的 `anydoc-to-markdown` flow 就是这么接的。

## 能力

| 能力 | 说明 |
|---|---|
| `ocr` | `image` 是图片或 PDF 路径（也可以传宿主解析过的 `{"$blob": …}`）；`format=json`（默认）返回文本、Markdown、行框、版面块，`text` 只返回纯文本，`markdown` 只返回 Markdown。PDF 用 `pages` 选页（`"1-3,5"` 或 `[1,3,5]`），缺省识别全部页 |

```sh
plugin call ocr ocr --arguments '{"image":"D:\\inbox\\scan.png","format":"markdown"}'
plugin call ocr ocr --arguments '{"image":"D:\\inbox\\scan.pdf","pages":"1-3","format":"markdown"}'
plugin call ocr ocr --arguments '{"image":"D:\\inbox\\scan.pdf","pages":[2,5],"format":"json"}'
```

PDF 输入的结果：`text` / `markdown` 是各页按空行拼接；`format=json` 时多出
`pageCount` 与 `pages[]`，每页一个对象（`page` 是 1 起的页码，其余字段同上）。
图片输入保持原来的单页形状。

JSON 结果的主要字段：

- `text`：按行拼接的纯文本
- `markdown`：Indra 生成的 Markdown
- `lines[]`：`text`、`bbox`、`confidence`
- `blocks[]`：`label`、`bbox`、`text`
- `width` / `height` / `rotation` / `skew` / `vertical`

## 网页界面

插件声明了 `ui: web`，控制台里打开这个插件的界面就是一个识别页：

- **拖入 / 选择文件**：PNG、JPEG、WebP、GIF、BMP、TIFF 或 PDF，直接上传识别；
- **粘贴截图**：`Ctrl/⌘ + V` 把剪贴板里的图贴进来（和拖入走同一条路）；
- **贴地址**：输入框填 `http(s)://…` 图片/PDF 地址回车，或者直接粘贴一个地址
  （剪贴板里是文字且以 http(s) 开头时会自动识别）。地址由宿主的
  `url.get` 下载成 blob，插件只拿 blob；
- 结果有 **Markdown / 文本 / 按行 / JSON** 四个视图，右上「复制」「下载」按当前
  视图取内容（`.md` / `.txt` / `.json`，文件名带时间戳）；
- **历史** 存在浏览器 `localStorage`（最多 20 条，不含原图），点一条可以回看，
  「清空」一键清掉。

图片不是以 base64 塞进 JSON-RPC 的：页面先把文件传到宿主 blob store，调用
`ocr` 时带 `{"image": {"$blob": "sha256:…"}}`，宿主把它解析成临时文件再交给
插件（见 `docs/plugin-blob.md`）。所以 `image` 既可以是路径，也可以是这个
blob 对象；blob 是宿主自己落的副本，不受 `read_root` 限制。

识别在本机 CPU 上完成，页面不会把图片发给任何外部服务。宿主单次调用默认
30 秒超时，很大的图或多页 PDF 可能来不及，需要在 `svcd.conf` 里调大
`default_timeout`。

## 配置

`config/config.json`：

```json
{
  "models_dir": "",
  "math": true,
  "keep_furniture": false,
  "table_heads": false,
  "workers": 1,
  "read_root": "",
  "pdf_dpi": 200,
  "pdf_max_pages": 40
}
```

- `models_dir` 留空使用包内 `payload/models/indra-ocr`；也可以指向自己的 Indra 模型目录。
- `math=true` 使用包内的 `math_*` 模型；默认开启，关闭后普通页面会更快。
- `workers` 是单次调用内的 CPU worker 数（1–8）。每个 worker 复制一份 ONNX 会话，内存随之增加。
- `read_root` 非空时，相对 `image` 从该目录解析，绝对路径越界会被拒绝；留空不限制路径。
- `pdf_dpi` 是 PDF 光栅化分辨率（72–600，默认 200）。扫描件太小会糊、太大只是更慢，200–300 够用。
- `pdf_max_pages` 是没给 `pages` 时一次最多识别多少页（默认 40）。每页渲染后单独识别，页数就是内存闸门；超了会提示用 `pages` 选页或调高配置。


## flow 示例

`examples/ocr-image.flow.json` 是一份 `flow/2.0` 定义，节点只调用 `ocr.ocr@0`，输入 `image`，输出 `text`：

```sh
flow upsert examples/ocr-image.flow.json
flow run ocr-image \
  --binding ocr.ocr@0=ocr \
  --input '{"image":"D:/inbox/scan.png"}'
```

服务模式和工具模式都能跑同一份定义：服务在运行时走协议通道；服务停着时宿主走 `capabilities[].hook`，一次调用加载一次模型。

## 模型与体积

包内默认带 Indra 1.1.0 的完整模型（det/rec/order/script/多语种识别/语言模型/数学公式），约 **96 MB**；加上 ONNX Runtime、Rust 可执行文件，`.spk` 约 **115 MB**。模型权重不进入 git，由 `build.sh` 按固定 SHA-256 下载并打进 `package/`。

Indra 权重使用 **modified OpenRAIL-M**，不是 Apache-2.0；商用前请读 `payload/licenses/INDRA-MODEL-LICENSE`。插件代码本身按仓库的 Apache-2.0 发布。

## 构建

```sh
plugin-tools build --platform x86_64-pc-windows-msvc
```

`build.sh` 会：

1. 从 `datalab-to/indra-ocr` 的 `v1.1.0` 标签下载模型到 `out/models-cache/`，校验 SHA-256；
2. 把模型和模型许可证放进 `package/payload/`；
3. 编译 Rust 可执行文件；
4. 把 `ort` 下载的 ONNX Runtime 动态库复制到 `package/payload/bin/`。

模型首次下载约 96 MB，之后复用缓存。

## 支持平台

`.plugin.json` 声明了 ONNX Runtime 有官方 CPU 预编译库的目标：

| 平台 | 状态 |
|---|---|
| `x86_64-pc-windows-msvc` | 已构建/本机验证 |
| `x86_64-unknown-linux-gnu` | 已构建/WSL 验证 |
| `aarch64-unknown-linux-gnu` | 已交叉构建，未在 ARM 机器运行 |
| `aarch64-apple-darwin` | CI 构建（本机无 macOS） |

不包含 `x86_64-apple-darwin`、musl 和 armv7：ONNX Runtime 1.31 没有这些目标的预编译 CPU 运行库。要支持它们，需要自己交叉编译 ONNX Runtime，插件本身不用改。

每个平台只带自己的运行库（`onnxruntime.dll` / `libonnxruntime.so` / `libonnxruntime.dylib`），不会把其它平台的库打进包。

## 注意

- 默认模型是完整集（含数学）；`math=true` 需要模型目录里有 `math_*` 文件，包内已带。
- Indra 权重是 **modified OpenRAIL-M**，许可证在 `payload/licenses/INDRA-MODEL-LICENSE`，商用前要确认。
- `.spk` 未签名，安装需要宿主 `allow_insecure_install = on`。

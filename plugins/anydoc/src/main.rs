// anydoc - local document conversion for svcd, powered by the anydoc crate.
//
// One capability: `convert` turns a document file into GitHub-Flavored
// Markdown. Scanned PDF pages are the one thing anydoc refuses to fake: the
// document errors with `NeedsOcr` instead of returning output that silently
// drops pages. We surface that as a normal result (`needsOcr` + page list) so a
// flow can route the same file to the `ocr` plugin, which rasterizes and reads
// it; the plugin itself never calls another plugin (the host has no such
// channel, see README).

mod config;

use anydoc::model::{AssetId, Block, CellSlot, Document, ImageSource, Inline};
use config::Config;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use svcd_plugin::{log_info, oneshot, serve, Context, Plugin, ToolOutcome};

const CAPABILITY: &str = "convert";
const ASSEMBLE: &str = "assemble";
const CLEAR_DATA: &str = "clear_data";
const BUNDLE: &str = "bundle";

struct Anydoc {
    config: Config,
    plugin_dir: Option<PathBuf>,
    /// `<plugin_dir>/data`: the one place the plugin may write its own files.
    /// The web page exports images below it and its "clear data" button wipes it.
    data_dir: Option<PathBuf>,
    /// `SVCD_TEMP_DIR`: `bundle` writes its zip into `incoming/` there so the
    /// host can materialize it as a blob the page downloads.
    temp_dir: Option<PathBuf>,
}

impl Plugin for Anydoc {
    const CAPABILITIES: &'static [&'static str] = &["convert", "assemble", "clear_data", "bundle"];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            CAPABILITY => self.convert(arguments),
            ASSEMBLE => self.assemble(arguments),
            CLEAR_DATA => self.clear_data(),
            BUNDLE => self.bundle(arguments),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }

    fn status(&self) -> Option<String> {
        Some(format!(
            "anydoc {}; read_root={}; max_bytes={}",
            env!("CARGO_PKG_VERSION"),
            self.config
                .read_root
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "(none)".to_string()),
            self.config.max_bytes
        ))
    }
}

impl Anydoc {
    fn convert(&self, arguments: &Value) -> ToolOutcome {
        let path = match document_argument(arguments, &self.config, self.plugin_dir.as_deref()) {
            Ok(path) => path,
            Err(error) => return ToolOutcome::error(error),
        };
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                return ToolOutcome::error(format!("读取 {} 失败：{error}", path.display()))
            }
        };
        if bytes.starts_with(b"%PDF-") {
            // PDF figures are not part of anydoc's document model, so they
            // cannot be exported; scanned pages are handled by the OCR flow.
            return self.convert_pdf(&path, &bytes);
        }
        match dir_argument(
            arguments,
            "images_dir",
            &self.config,
            self.plugin_dir.as_deref(),
            self.data_dir.as_deref(),
        ) {
            Ok(None) => self.whole_document(&path),
            Ok(Some(dir)) => self.convert_with_images(&path, &bytes, &dir, arguments),
            Err(error) => ToolOutcome::error(error),
        }
    }

    /// Document-model formats keep their embedded images in
    /// `Document::assets`, but anydoc's Markdown renderer only prints their
    /// alt text. Export the bytes next to the Markdown and turn that alt text
    /// into a link, in document order.
    fn convert_with_images(
        &self,
        path: &Path,
        bytes: &[u8],
        images_dir: &Path,
        arguments: &Value,
    ) -> ToolOutcome {
        let document = match anydoc::to_document(bytes, None) {
            Ok(document) => document,
            // No document model (or it did not parse): let anydoc report the
            // real error instead of guessing here.
            Err(_) => return self.whole_document(path),
        };
        let markdown = match anydoc::to_markdown(path) {
            Ok(markdown) => markdown,
            Err(error) => return outcome(path, error),
        };
        let anchors = collect_anchors(&document);
        if anchors.iter().all(|anchor| anchor.images.is_empty()) {
            return ToolOutcome::text(converted(markdown).to_string());
        }
        if let Err(error) = std::fs::create_dir_all(images_dir) {
            return ToolOutcome::error(format!(
                "创建图片目录 {} 失败：{error}",
                images_dir.display()
            ));
        }
        // The link target as the caller wrote it: the Markdown usually lands
        // wherever they point this directory at.
        let link_root = arguments
            .get("images_dir")
            .and_then(Value::as_str)
            .map(|value| value.trim().trim_end_matches(['\\', '/']))
            .unwrap_or("images");

        let mut exported = std::collections::HashMap::<AssetId, (String, String)>::new();
        let mut grouped: Vec<(String, Vec<(String, String)>)> = Vec::new();
        let mut skipped: Vec<Value> = Vec::new();
        for anchor in &anchors {
            let mut links = Vec::new();
            for image in &anchor.images {
                let Some(asset) = document.assets.get(image.asset.0) else {
                    skipped.push(json!({"alt": image.alt, "reason": "asset 不存在"}));
                    continue;
                };
                let (file, _media_type) = match exported.get(&image.asset) {
                    Some(entry) => entry.clone(),
                    None => {
                        let file = format!(
                            "{}.{}",
                            exported.len() + 1,
                            extension_for(&asset.media_type)
                        );
                        if let Err(error) = std::fs::write(images_dir.join(&file), &asset.bytes) {
                            return ToolOutcome::error(format!(
                                "写入图片 {} 失败：{error}",
                                images_dir.join(&file).display()
                            ));
                        }
                        let entry = (file, asset.media_type.clone());
                        exported.insert(image.asset, entry.clone());
                        entry
                    }
                };
                links.push((image.alt.clone(), format!("{link_root}/{file}")));
            }
            // Anchors without images still matter: they move the cursor, so a
            // later image-only block lands after the text that precedes it.
            grouped.push((anchor.text.clone(), links));
        }
        let (markdown, unlinked) = insert_links(&markdown, &grouped);
        skipped.extend(unlinked);
        let files: Vec<Value> = exported
            .values()
            .map(|(file, media_type)| json!({"file": file, "mediaType": media_type}))
            .collect();
        ToolOutcome::text(
            json!({
                "markdown": markdown,
                "needsOcr": false,
                "bytes": markdown.len(),
                "images": files,
                "skipped": skipped,
            })
            .to_string(),
        )
    }

    /// A PDF is read page by page: pages with a text layer keep anydoc's
    /// Markdown, pages anydoc cannot read are reported for the OCR plugin, and
    /// `assemble` puts the two back together in page order.
    ///
    /// Whole documents with no scanned page take the plain `anydoc::to_markdown`
    /// path, so their output is byte-for-byte what anydoc would produce.
    fn convert_pdf(&self, path: &Path, bytes: &[u8]) -> ToolOutcome {
        let process = match pdf_inspector::process_pdf_mem(bytes) {
            Ok(process) => process,
            Err(error) => {
                return ToolOutcome::error(format!("解析 PDF {} 失败：{error}", path.display()))
            }
        };
        if process.pages_needing_ocr.is_empty() {
            return self.whole_document(path);
        }
        // Detection samples content streams and over-reports short or
        // image-heavy text pages; extraction knows which of them yielded none.
        let flagged: Vec<u32> = process
            .pages_needing_ocr
            .iter()
            .map(|page| page.saturating_sub(1))
            .collect();
        let checked = match pdf_inspector::extract_pages_markdown_mem(bytes, Some(&flagged)) {
            Ok(checked) => checked,
            Err(error) => {
                return ToolOutcome::error(format!("解析 PDF {} 失败：{error}", path.display()))
            }
        };
        if checked.pages_needing_ocr.is_empty() {
            return self.whole_document(path);
        }
        let all = match pdf_inspector::extract_pages_markdown_mem(bytes, None) {
            Ok(all) => all,
            Err(error) => {
                return ToolOutcome::error(format!("解析 PDF {} 失败：{error}", path.display()))
            }
        };
        let text_pages: Vec<Value> = all
            .pages
            .iter()
            .filter(|page| !page.needs_ocr && !page.markdown.trim().is_empty())
            .map(|page| {
                json!({
                    "page": page.page + 1,
                    "markdown": page.markdown,
                })
            })
            .collect();
        ToolOutcome::text(
            json!({
                "markdown": "",
                "needsOcr": true,
                "pages": checked.pages_needing_ocr,
                "pageCount": process.page_count,
                "textPages": text_pages,
            })
            .to_string(),
        )
    }

    /// The plain anydoc path, kept in one place so both callers report the same
    /// shapes and errors.
    fn whole_document(&self, path: &Path) -> ToolOutcome {
        match anydoc::to_markdown(path) {
            Ok(markdown) => ToolOutcome::text(converted(markdown).to_string()),
            Err(error) => outcome(path, error),
        }
    }

    /// Put the document back together: every part is one page of Markdown, from
    /// anydoc (text pages) or from the OCR plugin (scanned pages). Parts are
    /// ordered by page number; a page that had no text at all is dropped.
    fn assemble(&self, arguments: &Value) -> ToolOutcome {
        let Some(parts) = arguments.get("parts").and_then(Value::as_array) else {
            return ToolOutcome::error("缺少参数 parts（[{page, markdown}]）");
        };
        let mut pages = std::collections::BTreeMap::<u32, String>::new();
        for part in parts {
            let Some(page) = part.get("page").and_then(Value::as_u64) else {
                return ToolOutcome::error("parts 里每一项都要有整数 page");
            };
            let Some(markdown) = part.get("markdown").and_then(Value::as_str) else {
                return ToolOutcome::error("parts 里每一项都要有字符串 markdown");
            };
            let markdown = markdown.trim();
            if markdown.is_empty() {
                continue;
            }
            if page > u32::MAX as u64 {
                return ToolOutcome::error("parts 里的 page 超出范围");
            }
            // 后写的覆盖先写的：OCR 段排在文字段后面。
            pages.insert(page as u32, markdown.to_string());
        }
        if pages.is_empty() {
            return ToolOutcome::error("parts 里没有可拼装的页面");
        }
        let numbers: Vec<u32> = pages.keys().copied().collect();
        let mut markdown = pages.values().cloned().collect::<Vec<_>>().join("\n\n");
        markdown.push('\n');
        ToolOutcome::text(
            json!({
                "markdown": markdown,
                "pages": numbers,
                "bytes": markdown.len(),
            })
            .to_string(),
        )
    }
}

impl Anydoc {
    /// Wipe the plugin's own data directory: exported images, half-written
    /// scratch, everything under `<plugin_dir>/data`. The directory itself
    /// stays, and nothing outside it is touched.
    fn clear_data(&self) -> ToolOutcome {
        let Some(data_dir) = &self.data_dir else {
            return ToolOutcome::error("宿主没有给插件数据目录（SVCD_PLUGIN_DIR 未设置）");
        };
        let entries = match std::fs::read_dir(data_dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return ToolOutcome::text(
                    json!({"removed": 0, "bytes": 0, "failed": []}).to_string(),
                )
            }
            Err(error) => {
                return ToolOutcome::error(format!(
                    "读取数据目录 {} 失败：{error}",
                    data_dir.display()
                ))
            }
        };
        let mut removed = 0u64;
        let mut bytes = 0u64;
        let mut failed = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            // A symlink is removed as a link, never followed into the target.
            let result = if metadata.is_dir() {
                let size = directory_bytes(&path);
                std::fs::remove_dir_all(&path).map(|()| size)
            } else {
                std::fs::remove_file(&path).map(|()| metadata.len())
            };
            match result {
                Ok(size) => {
                    removed += 1;
                    bytes += size;
                }
                Err(error) => failed.push(json!({
                    "path": path.display().to_string(),
                    "error": error.to_string(),
                })),
            }
        }
        ToolOutcome::text(
            json!({
                "removed": removed,
                "bytes": bytes,
                "failed": failed,
            })
            .to_string(),
        )
    }

    /// Zip the Markdown with the exported images so the page downloads one
    /// file. Only called when a conversion actually exported images; a plain
    /// conversion downloads the `.md` alone.
    fn bundle(&self, arguments: &Value) -> ToolOutcome {
        let Some(temp_dir) = &self.temp_dir else {
            return ToolOutcome::error("宿主没有给临时目录（SVCD_TEMP_DIR 未设置）");
        };
        let name = arguments
            .get("name")
            .and_then(Value::as_str)
            .map(safe_stem)
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "document".to_string());
        let markdown = match markdown_argument(arguments) {
            Ok(bytes) => bytes,
            Err(error) => return ToolOutcome::error(error),
        };
        let dir = match dir_argument(
            arguments,
            "dir",
            &self.config,
            self.plugin_dir.as_deref(),
            self.data_dir.as_deref(),
        ) {
            Ok(Some(dir)) => dir,
            Ok(None) => return ToolOutcome::error("缺少参数 dir（导出的图片目录）"),
            Err(error) => return ToolOutcome::error(error),
        };
        let incoming = temp_dir.join("incoming");
        if let Err(error) = std::fs::create_dir_all(&incoming) {
            return ToolOutcome::error(format!("创建 {} 失败：{error}", incoming.display()));
        }
        let path = incoming.join(format!(
            "anydoc-{}-{}.zip",
            stamp_millis(),
            std::process::id()
        ));
        if let Err(error) = write_bundle(&path, &name, &markdown, &dir) {
            let _ = std::fs::remove_file(&path);
            return ToolOutcome::error(error);
        }
        ToolOutcome::Blob {
            path,
            name: format!("{name}.zip"),
            mime_type: "application/zip".to_string(),
        }
    }
}

/// The Markdown to bundle: a plain string, or a `$blob` the host materialized.
fn markdown_argument(arguments: &Value) -> Result<Vec<u8>, String> {
    match arguments.get("markdown") {
        Some(Value::String(text)) => Ok(text.clone().into_bytes()),
        Some(value) => {
            let path = value
                .get("path")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "markdown 需要是字符串或 $blob 物化对象".to_string())?;
            std::fs::read(path).map_err(|error| format!("读取 Markdown {path} 失败：{error}"))
        }
        None => Err("缺少参数 markdown".to_string()),
    }
}

/// A file name safe to put inside the zip: no directories, no control chars.
fn safe_stem(raw: &str) -> String {
    raw.rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .chars()
        .filter(|ch| !ch.is_control())
        .take(80)
        .collect::<String>()
        .trim()
        .to_string()
}

fn stamp_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis())
        .unwrap_or(0)
}

/// `<name>.md` plus `images/*` from `images_dir`, deflated into one archive.
fn write_bundle(path: &Path, name: &str, markdown: &[u8], images_dir: &Path) -> Result<(), String> {
    use std::io::Write;

    let file = std::fs::File::create(path)
        .map_err(|error| format!("创建压缩包 {} 失败：{error}", path.display()))?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o644);
    let bundle_error = |error: zip::result::ZipError| format!("写压缩包失败：{error}");
    zip.start_file(format!("{name}.md"), options)
        .map_err(bundle_error)?;
    zip.write_all(markdown)
        .map_err(|error| format!("写压缩包失败：{error}"))?;
    if images_dir.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(images_dir)
            .map_err(|error| format!("读取图片目录 {} 失败：{error}", images_dir.display()))?
            .flatten()
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let Ok(metadata) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            let file_name = entry.file_name().to_string_lossy().to_string();
            if file_name.contains(['/', '\\']) {
                continue;
            }
            let bytes = std::fs::read(entry.path())
                .map_err(|error| format!("读取图片 {} 失败：{error}", entry.path().display()))?;
            zip.start_file(format!("images/{file_name}"), options)
                .map_err(bundle_error)?;
            zip.write_all(&bytes)
                .map_err(|error| format!("写压缩包失败：{error}"))?;
        }
    }
    zip.finish()
        .map_err(|error| format!("写完压缩包失败：{error}"))?;
    Ok(())
}

/// Recursive byte count for the "removed" report; unreadable entries count as
/// zero rather than aborting the cleanup.
fn directory_bytes(path: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(entries) = std::fs::read_dir(path) else {
        return total;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.is_dir() {
            total += directory_bytes(&path);
        } else {
            total += metadata.len();
        }
    }
    total
}

/// The success shape. `bytes` is the UTF-8 length, which is what the caller
/// pays for when the value travels through the journal.
fn converted(markdown: String) -> Value {
    json!({
        "markdown": markdown,
        "needsOcr": false,
        "bytes": markdown.len(),
    })
}

/// Map a failed conversion to what the caller sees.
///
/// `NeedsOcr` is a normal outcome, not an error: anydoc names the pages it
/// cannot read, and a flow turns that into the `ocr` plugin's input. Every
/// other variant is the document's (or our) problem and stays an error.
fn outcome(path: &Path, error: anydoc::ConvertError) -> ToolOutcome {
    match error {
        anydoc::ConvertError::NeedsOcr { pages, page_count } => ToolOutcome::text(
            json!({
                "markdown": "",
                "needsOcr": true,
                "pages": pages,
                "pageCount": page_count,
            })
            .to_string(),
        ),
        other => ToolOutcome::error(format!("转换 {} 失败：{other}", path.display())),
    }
}

/// One leaf block of the document: the plain text Markdown renders for it, and
/// the embedded images that live inside it, in order.
///
/// The renderer only emits an image's alt text, so the surrounding block text
/// is the anchor that tells us where in the Markdown the image sits.
struct Anchor {
    text: String,
    images: Vec<ImageRef>,
}

/// An embedded image: the alt text as the renderer will see it, and the asset
/// its bytes live in.
struct ImageRef {
    alt: String,
    asset: AssetId,
}

fn collect_anchors(document: &Document) -> Vec<Anchor> {
    let mut anchors = Vec::new();
    walk_anchors(&document.blocks, &mut anchors);
    anchors
}

fn walk_anchors(blocks: &[Block], anchors: &mut Vec<Anchor>) {
    for block in blocks {
        match block {
            Block::Heading { content, .. } => push_anchor(content, anchors),
            Block::Paragraph(inlines) => push_anchor(inlines, anchors),
            Block::List(list) => {
                for item in &list.items {
                    walk_anchors(&item.blocks, anchors);
                }
            }
            Block::Table(table) => {
                for row in &table.grid {
                    for slot in row {
                        if let CellSlot::Origin(cell) = slot {
                            walk_anchors(&cell.blocks, anchors);
                        }
                    }
                }
            }
            Block::BlockQuote(inner) => walk_anchors(inner, anchors),
            _ => {}
        }
    }
}

fn push_anchor(inlines: &[Inline], anchors: &mut Vec<Anchor>) {
    let text = anydoc::model::inlines_to_plain_text(inlines)
        .trim()
        .to_string();
    let mut images = Vec::new();
    walk_inlines(inlines, &mut images);
    if text.is_empty() && images.is_empty() {
        return;
    }
    anchors.push(Anchor { text, images });
}

fn walk_inlines(inlines: &[Inline], images: &mut Vec<ImageRef>) {
    for inline in inlines {
        match inline {
            Inline::Image {
                alt,
                source: ImageSource::Asset(asset),
            } => images.push(ImageRef {
                alt: alt.clone(),
                asset: *asset,
            }),
            Inline::Link { content, .. } => walk_inlines(content, images),
            _ => {}
        }
    }
}

/// File extension for an exported asset. The media type decides; unknown
/// payloads keep a neutral `.bin` instead of inventing an image format.
fn extension_for(media_type: &str) -> &'static str {
    match media_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/tiff" => "tiff",
        "image/svg+xml" => "svg",
        "image/emf" | "image/x-emf" => "emf",
        "image/wmf" | "image/x-wmf" => "wmf",
        _ => "bin",
    }
}

/// `images_dir`: where to write the embedded images. Relative paths resolve
/// below `read_root` like document paths, and an absolute path outside it is
/// refused, so a read boundary also bounds where the plugin writes.
fn dir_argument(
    arguments: &Value,
    key: &str,
    config: &Config,
    plugin_dir: Option<&Path>,
    data_dir: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    let Some(raw) = arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        let Some(root) = &config.read_root else {
            return Ok(Some(path));
        };
        let root = resolve_root(root, plugin_dir)?;
        if !path.starts_with(&root) {
            return Err(format!(
                "{key} {} 不在 read_root {} 内",
                path.display(),
                root.display()
            ));
        }
        return Ok(Some(path));
    }
    // Relative directories are the web page's form: they land under the
    // plugin's own data dir, which is also what `clear_data` wipes.
    if let Some(root) = &config.read_root {
        return Ok(Some(resolve_root(root, plugin_dir)?.join(path)));
    }
    if let Some(data_dir) = data_dir {
        return Ok(Some(data_dir.join(path)));
    }
    Ok(Some(path))
}

fn resolve_root(root: &Path, plugin_dir: Option<&Path>) -> Result<PathBuf, String> {
    let root = if root.is_absolute() {
        root.to_path_buf()
    } else {
        plugin_dir.unwrap_or_else(|| Path::new(".")).join(root)
    };
    root.canonicalize()
        .map_err(|error| format!("read_root {} 不可用：{error}", root.display()))
}

/// Replace each image's alt text with `![alt](link)`, in document order.
///
/// The renderer already turned every embedded image into its alt text, so the
/// alt text is the only anchor we have. A line that is exactly the alt wins
/// (an image on its own line is the common case); otherwise the next
/// occurrence in the text is used. Images whose alt cannot be located are
/// reported, never silently dropped.
fn insert_links(
    markdown: &str,
    anchors: &[(String, Vec<(String, String)>)],
) -> (String, Vec<Value>) {
    let mut out = String::with_capacity(markdown.len() + anchors.len() * 48);
    let mut cursor = 0usize;
    let mut skipped = Vec::new();
    for (text, images) in anchors {
        // A block that is nothing but images has no text to anchor on: put its
        // links where the block sits, i.e. right where the previous one ended.
        if text.is_empty() {
            if images.is_empty() {
                continue;
            }
            if !out.is_empty() && !out.ends_with('\n') {
                out.push_str("\n\n");
            }
            for (index, (alt, link)) in images.iter().enumerate() {
                if index > 0 {
                    out.push_str("\n\n");
                }
                out.push_str(&image_markdown(alt, link));
            }
            out.push_str("\n\n");
            continue;
        }
        let Some((start, end)) = find_anchor(markdown, cursor, text) else {
            for (alt, _link) in images {
                skipped.push(json!({"alt": alt, "reason": "Markdown 里找不到这段文本"}));
            }
            continue;
        };
        if images.is_empty() {
            // Walk past it so a later image block lands after this block.
            push_chunk(&mut out, &markdown[cursor..end]);
            cursor = end;
            continue;
        }
        push_chunk(&mut out, &markdown[cursor..start]);
        // An image-only paragraph renders as exactly its alt text, so the
        // anchor *is* the image: replace it in place.
        let only_image = images.len() == 1 && images[0].0.trim() == text;
        if only_image {
            out.push_str(&image_markdown(&images[0].0, &images[0].1));
        } else {
            out.push_str(&markdown[start..end]);
            for (alt, link) in images {
                out.push_str("\n\n");
                out.push_str(&image_markdown(alt, link));
            }
        }
        cursor = end;
    }
    push_chunk(&mut out, &markdown[cursor..]);
    (out, skipped)
}

/// Append a chunk of the original Markdown, dropping its leading newlines when
/// the output already ends with a blank line. Both sides think they are adding
/// the separator, and one of them has to give.
fn push_chunk(out: &mut String, chunk: &str) {
    if out.ends_with("\n\n") {
        out.push_str(chunk.trim_start_matches('\n'));
    } else {
        out.push_str(chunk);
    }
}

fn image_markdown(alt: &str, link: &str) -> String {
    format!("![{}]({})", escape_alt(alt), link)
}

/// Where the block's text sits, searching forward from `from`. The anchor is
/// the text the renderer emitted for that block, so a plain substring match is
/// enough: an image-only paragraph is exactly its alt text, and replacing that
/// substring replaces the whole line.
fn find_anchor(markdown: &str, from: usize, text: &str) -> Option<(usize, usize)> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let hay = &markdown[from..];
    if let Some(index) = hay.find(text) {
        return Some((from + index, from + index + text.len()));
    }
    loose_find(hay, text).map(|(start, end)| (from + start, from + end))
}

/// Find `needle` allowing one backslash before any matched character, which is
/// how the Markdown renderer escapes `_`, `*`, `[`, and friends.
fn loose_find(hay: &str, needle: &str) -> Option<(usize, usize)> {
    let hay_chars: Vec<(usize, char)> = hay.char_indices().collect();
    let wanted: Vec<char> = needle.chars().collect();
    for start_index in 0..hay_chars.len() {
        let mut position = start_index;
        let mut matched = 0usize;
        for want in &wanted {
            if position < hay_chars.len() && hay_chars[position].1 == '\\' {
                position += 1;
            }
            match hay_chars.get(position) {
                Some((_, found)) if found == want => {
                    position += 1;
                    matched += 1;
                }
                _ => break,
            }
        }
        if matched == wanted.len() && !wanted.is_empty() {
            let start = hay_chars[start_index].0;
            let end = hay_chars
                .get(position.wrapping_sub(1))
                .map(|(offset, ch)| offset + ch.len_utf8())
                .unwrap_or(start);
            return Some((start, end));
        }
    }
    None
}

/// Escape what would break a Markdown link label.
fn escape_alt(alt: &str) -> String {
    alt.replace('\\', "\\\\")
        .replace(']', "\\]")
        .replace('[', "\\[")
}

/// `path`: a document path. With `read_root`, relative paths resolve below it,
/// an absolute path outside it is refused, and the file size cap is enforced
/// before any parser sees the bytes.
fn document_argument(
    arguments: &Value,
    config: &Config,
    plugin_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    // `{"$blob": "sha256:…"}` is materialized by the host into
    // `{"$blob": …, "path": "<temp>/…", "size": n}` before the call. That file
    // lives in the host's temp root, outside `read_root`, so the boundary only
    // applies to the caller-supplied `path` form.
    if let Some(input) = arguments.get("input") {
        let path = input
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "input 里缺少 path（$blob 没有物化？）".to_string())?;
        if let Some(size) = input.get("size").and_then(Value::as_u64) {
            if size > config.max_bytes {
                return Err(format!(
                    "上传的文件有 {size} 字节，超过 max_bytes={}",
                    config.max_bytes
                ));
            }
        }
        return Ok(PathBuf::from(path));
    }
    let raw = arguments
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "缺少参数 path（文档路径）".to_string())?;
    let path = PathBuf::from(raw);
    let candidate = match &config.read_root {
        None => path,
        Some(root) => {
            let root = if root.is_absolute() {
                root.clone()
            } else {
                plugin_dir.unwrap_or_else(|| Path::new(".")).join(root)
            };
            let root = root
                .canonicalize()
                .map_err(|error| format!("read_root {} 不可用：{error}", root.display()))?;
            let candidate = if path.is_absolute() {
                path
            } else {
                root.join(path)
            };
            let candidate = candidate
                .canonicalize()
                .map_err(|error| format!("文档 {} 不可用：{error}", candidate.display()))?;
            if !candidate.starts_with(&root) {
                return Err(format!(
                    "文档 {} 不在 read_root {} 内",
                    candidate.display(),
                    root.display()
                ));
            }
            candidate
        }
    };
    let metadata = std::fs::metadata(&candidate)
        .map_err(|error| format!("文档 {} 不可用：{error}", candidate.display()))?;
    if !metadata.is_file() {
        return Err(format!("{} 不是文件", candidate.display()));
    }
    if metadata.len() > config.max_bytes {
        return Err(format!(
            "文档 {} 有 {} 字节，超过 max_bytes={}",
            candidate.display(),
            metadata.len(),
            config.max_bytes
        ));
    }
    Ok(candidate)
}

fn check_config() -> ExitCode {
    let Some(path) = std::env::var("SVCD_CONFIG")
        .ok()
        .filter(|value| !value.is_empty())
    else {
        eprintln!("anydoc: no config to check: SVCD_CONFIG is unset");
        return ExitCode::FAILURE;
    };
    match Config::check(Path::new(&path)) {
        Ok(config) => {
            println!("{}", config.summary());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("anydoc: {error}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--check-config") {
        return check_config();
    }

    let context = Context::from_env();
    let config = match Config::load(context.config_path()) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("anydoc: {error}");
            return ExitCode::FAILURE;
        }
    };
    let plugin_dir = context.plugin_dir().map(PathBuf::from);
    let data_dir = context.data_dir().map(PathBuf::from);
    let temp_dir = context.temp_dir().map(PathBuf::from);
    let app = Anydoc {
        config,
        plugin_dir,
        data_dir,
        temp_dir,
    };

    // Dual-mode hook entry. The host runs `<exec> convert` with the caller's
    // arguments on stdin; anything else starts the long-lived service.
    if let Some(capability) = args.first() {
        if capability == CAPABILITY {
            return match oneshot(app, CAPABILITY) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    let line = format!("anydoc.{CAPABILITY}: {error}");
                    println!("{line}");
                    eprintln!("anydoc: {line}");
                    ExitCode::FAILURE
                }
            };
        }
    }

    log_info!("starting anydoc service");
    serve(context, app);
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let mut dir = std::env::temp_dir();
        dir.push(format!("anydoc-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir.join(name)
    }

    /// The tests only ever expect one of the two text outcomes; anything else
    /// names what happened instead of panicking on a missing `Debug`.
    fn text_of(outcome: ToolOutcome) -> String {
        match outcome {
            ToolOutcome::Text(text) => text,
            ToolOutcome::Error(text) => panic!("unexpected error: {text}"),
            ToolOutcome::Blob { name, .. } => panic!("unexpected blob: {name}"),
        }
    }

    fn error_of(outcome: ToolOutcome) -> String {
        match outcome {
            ToolOutcome::Error(text) => text,
            ToolOutcome::Text(text) => panic!("unexpected text: {text}"),
            ToolOutcome::Blob { name, .. } => panic!("unexpected blob: {name}"),
        }
    }

    #[test]
    fn declared_capabilities_match_the_manifest() {
        let mut declared = svcd_plugin::declared_capabilities(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/package/manifest.json"
        ))
        .expect("read the manifest");
        declared.sort();

        let mut implemented: Vec<String> = Anydoc::CAPABILITIES
            .iter()
            .map(|name| name.to_string())
            .collect();
        implemented.sort();

        assert_eq!(
            declared, implemented,
            "package/manifest.json and Anydoc::CAPABILITIES drifted apart"
        );
    }

    #[test]
    fn a_csv_document_becomes_a_markdown_table() {
        let path = temp_path("numbers.csv");
        std::fs::write(&path, "name,count\nalpha,1\nbeta,2\n").expect("write csv");
        let app = Anydoc {
            config: Config::default(),
            plugin_dir: None,
            data_dir: None,
            temp_dir: None,
        };
        let text = text_of(app.convert(&json!({"path": path.to_string_lossy()})));
        let value: Value = serde_json::from_str(&text).expect("json result");
        assert_eq!(value["needsOcr"], json!(false));
        let markdown = value["markdown"].as_str().expect("markdown");
        assert!(markdown.contains("alpha"), "{markdown}");
        assert!(markdown.contains("|"), "a csv becomes a table: {markdown}");
    }

    #[test]
    fn a_scanned_pdf_is_reported_as_needs_ocr() {
        let error = anydoc::ConvertError::NeedsOcr {
            pages: vec![2, 3],
            page_count: 5,
        };
        let text = text_of(outcome(Path::new("scan.pdf"), error));
        let value: Value = serde_json::from_str(&text).expect("json result");
        assert_eq!(value["needsOcr"], json!(true));
        assert_eq!(value["pages"], json!([2, 3]));
        assert_eq!(value["pageCount"], json!(5));
        assert_eq!(value["markdown"], json!(""));
    }

    #[test]
    fn an_unknown_format_is_an_error() {
        let path = temp_path("blob.unknown");
        std::fs::write(&path, b"\x00\x01not a document").expect("write");
        let app = Anydoc {
            config: Config::default(),
            plugin_dir: None,
            data_dir: None,
            temp_dir: None,
        };
        let text = error_of(app.convert(&json!({"path": path.to_string_lossy()})));
        assert!(text.contains("失败"), "{text}");
    }

    fn app() -> Anydoc {
        Anydoc {
            config: Config::default(),
            plugin_dir: None,
            data_dir: None,
            temp_dir: None,
        }
    }

    fn asset_image(alt: &str, id: usize) -> Inline {
        Inline::Image {
            alt: alt.to_string(),
            source: ImageSource::Asset(AssetId(id)),
        }
    }

    fn document_with(blocks: Vec<Block>) -> Document {
        Document {
            blocks,
            notes: Vec::new(),
            assets: Vec::new(),
        }
    }

    #[test]
    fn collect_anchors_walks_quotes_tables_and_links_in_order() {
        use anydoc::model::{Cell, Table, TableKind};
        let quoted = Block::BlockQuote(vec![Block::Paragraph(vec![asset_image("引用里的图", 1)])]);
        let table = Block::Table(Table {
            grid: vec![vec![CellSlot::Origin(Cell {
                blocks: vec![Block::Paragraph(vec![asset_image("表格里的图", 2)])],
                col_span: 1,
                row_span: 1,
            })]],
            header_rows: 0,
            kind: TableKind::Data,
        });
        let mixed = Block::Paragraph(vec![Inline::plain("看图："), asset_image("链接里的图", 3)]);
        let document = document_with(vec![
            Block::Heading {
                level: 1,
                anchor: None,
                content: vec![Inline::plain("标题")],
            },
            quoted,
            table,
            mixed,
        ]);
        let anchors = collect_anchors(&document);
        let images: Vec<&str> = anchors
            .iter()
            .flat_map(|anchor| anchor.images.iter().map(|image| image.alt.as_str()))
            .collect();
        assert_eq!(images, vec!["引用里的图", "表格里的图", "链接里的图"]);
        assert_eq!(anchors[0].text, "标题");
        assert_eq!(anchors[3].text, "看图：链接里的图");
    }

    #[test]
    fn an_image_only_block_replaces_its_alt_line() {
        // anydoc 把独占一行的嵌入图片渲染成一行 alt 文本。
        let markdown = "# 图片测试\n\n下面是一张图片：\n\n扫描件示意图\n\n图片之后的段落。\n";
        let (out, skipped) = insert_links(
            markdown,
            &[(
                "扫描件示意图".to_string(),
                vec![("扫描件示意图".to_string(), "images/1.png".to_string())],
            )],
        );
        assert!(skipped.is_empty(), "{skipped:?}");
        assert_eq!(
            out,
            "# 图片测试\n\n下面是一张图片：\n\n![扫描件示意图](images/1.png)\n\n图片之后的段落。\n"
        );
    }

    #[test]
    fn a_block_without_text_puts_the_link_after_the_previous_block() {
        // 图片没有 alt：渲染器什么都不输出，块里也没有文字可锚。
        let markdown = "# 标题\n\n第一段文字。\n\n图片后的段落。\n";
        let (out, skipped) = insert_links(
            markdown,
            &[(
                String::new(),
                vec![(String::new(), "images/1.png".to_string())],
            )],
        );
        assert!(skipped.is_empty(), "{skipped:?}");
        assert_eq!(
            out,
            "![](images/1.png)\n\n# 标题\n\n第一段文字。\n\n图片后的段落。\n"
        );
    }

    #[test]
    fn a_pure_image_block_lands_where_it_sits_in_the_document() {
        let markdown = "# 标题\n\n第一段文字。\n\n图片后的段落。\n";
        let (out, skipped) = insert_links(
            markdown,
            &[
                ("标题".to_string(), Vec::new()),
                ("第一段文字。".to_string(), Vec::new()),
                (
                    String::new(),
                    vec![(String::new(), "images/1.png".to_string())],
                ),
                ("图片后的段落。".to_string(), Vec::new()),
            ],
        );
        assert!(skipped.is_empty(), "{skipped:?}");
        assert_eq!(
            out,
            "# 标题\n\n第一段文字。\n\n![](images/1.png)\n\n图片后的段落。\n"
        );
    }

    #[test]
    fn a_text_block_appends_its_images_after_the_text() {
        let markdown = "前文 示意图 后文\n";
        let (out, skipped) = insert_links(
            markdown,
            &[(
                "前文 示意图 后文".to_string(),
                vec![("示意图".to_string(), "images/2.png".to_string())],
            )],
        );
        assert!(skipped.is_empty(), "{skipped:?}");
        assert_eq!(out, "前文 示意图 后文\n\n![示意图](images/2.png)\n");
    }

    #[test]
    fn insert_links_tolerates_the_renderer_backslash_escapes() {
        // Renderer escaped the underscore in the visible text.
        let markdown = "看图 a\\_b 结束\n";
        let (out, _skipped) = insert_links(
            markdown,
            &[(
                "a_b".to_string(),
                vec![("a_b".to_string(), "images/3.png".to_string())],
            )],
        );
        assert!(out.contains("](images/3.png)"), "{out}");
    }

    #[test]
    fn a_block_that_is_not_in_the_markdown_is_reported() {
        let (_out, skipped) = insert_links(
            "没有这张图\n",
            &[(
                "缺失的图".to_string(),
                vec![("缺失的图".to_string(), "images/4.png".to_string())],
            )],
        );
        assert_eq!(skipped.len(), 1, "{skipped:?}");
        assert_eq!(skipped[0]["alt"], json!("缺失的图"));
    }

    #[test]
    fn bundle_writes_markdown_and_images_into_one_zip() {
        let data = scratch("bundle-data");
        let images = data.join("images");
        std::fs::create_dir_all(&images).expect("images dir");
        std::fs::write(images.join("1.png"), b"png-bytes").expect("write png");
        let temp = scratch("bundle-temp");
        let app = Anydoc {
            config: Config::default(),
            plugin_dir: None,
            data_dir: Some(data.clone()),
            temp_dir: Some(temp.clone()),
        };
        let outcome = app.bundle(&json!({
            "markdown": "# 标题\n",
            "dir": "images",
            "name": "../报告"
        }));
        let path = match outcome {
            ToolOutcome::Blob {
                path,
                name,
                mime_type,
            } => {
                assert_eq!(name, "报告.zip");
                assert_eq!(mime_type, "application/zip");
                path
            }
            ToolOutcome::Text(text) => panic!("unexpected text: {text}"),
            ToolOutcome::Error(text) => panic!("unexpected error: {text}"),
        };
        assert!(
            path.starts_with(temp.join("incoming")),
            "{}",
            path.display()
        );
        let mut archive =
            zip::ZipArchive::new(std::fs::File::open(&path).expect("open zip")).expect("zip");
        assert_eq!(archive.len(), 2);
        assert!(archive.by_name("报告.md").is_ok(), "markdown entry");
        assert!(archive.by_name("images/1.png").is_ok(), "image entry");
    }

    #[test]
    fn bundle_without_a_temp_dir_is_an_error() {
        let text = error_of(app().bundle(&json!({"markdown": "x", "dir": "."})));
        assert!(text.contains("临时目录"), "{text}");
    }

    #[test]
    fn safe_stem_drops_directories_and_control_characters() {
        assert_eq!(safe_stem("../a/b\u{0}c"), "bc");
        assert_eq!(safe_stem("报告"), "报告");
        assert_eq!(safe_stem(""), "");
    }

    #[test]
    fn extension_for_maps_the_common_media_types() {
        assert_eq!(extension_for("image/png"), "png");
        assert_eq!(extension_for("image/jpeg; charset=binary"), "jpg");
        assert_eq!(extension_for("image/svg+xml"), "svg");
        assert_eq!(extension_for("application/octet-stream"), "bin");
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("anydoc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn clear_data_wipes_the_data_dir_and_keeps_the_dir_itself() {
        let data = scratch("clear");
        std::fs::create_dir_all(data.join("images")).expect("images dir");
        std::fs::write(data.join("a.txt"), b"hello").expect("write");
        std::fs::write(data.join("images/1.png"), b"png").expect("write");
        let app = Anydoc {
            config: Config::default(),
            plugin_dir: None,
            data_dir: Some(data.clone()),
            temp_dir: None,
        };
        let value: Value = serde_json::from_str(&text_of(app.clear_data())).expect("json");
        assert_eq!(value["removed"], json!(2), "{value}");
        assert_eq!(value["bytes"], json!(8), "{value}");
        assert!(data.is_dir(), "数据目录本身要留着");
        assert_eq!(std::fs::read_dir(&data).expect("read").count(), 0);
    }

    #[test]
    fn clear_data_without_a_data_dir_is_an_error() {
        let text = error_of(app().clear_data());
        assert!(text.contains("数据目录"), "{text}");
    }

    #[test]
    fn a_relative_images_dir_lands_in_the_data_dir() {
        let data = scratch("images-dir");
        let dir = dir_argument(
            &json!({"images_dir": "images"}),
            "images_dir",
            &Config::default(),
            None,
            Some(&data),
        )
        .expect("images dir")
        .expect("some");
        assert_eq!(dir, data.join("images"));
    }

    #[test]
    fn a_blob_input_skips_the_read_root_boundary() {
        let root = scratch("blob-root");
        let outside = std::env::temp_dir().join("anydoc-blob-outside.docx");
        let config = Config {
            read_root: Some(root),
            ..Config::default()
        };
        let path = document_argument(
            &json!({"input": {"$blob": "sha256:abc", "path": outside.to_string_lossy(), "size": 12}}),
            &config,
            None,
        )
        .expect("blob path");
        assert_eq!(path, outside);
    }

    #[test]
    fn a_blob_input_over_max_bytes_is_refused() {
        let config = Config {
            read_root: None,
            max_bytes: 8,
        };
        let error = document_argument(
            &json!({"input": {"path": "C:/tmp/x.docx", "size": 128}}),
            &config,
            None,
        )
        .expect_err("too large");
        assert!(error.contains("max_bytes"), "{error}");
    }

    #[test]
    fn assemble_orders_parts_by_page_number() {
        let text = text_of(app().assemble(&json!({
            "parts": [
                {"page": 3, "markdown": "## 第三页"},
                {"page": 1, "markdown": "# 第一页"},
                {"page": 2, "markdown": "扫描页 OCR"},
            ]
        })));
        let value: Value = serde_json::from_str(&text).expect("json");
        assert_eq!(
            value["markdown"],
            json!("# 第一页\n\n扫描页 OCR\n\n## 第三页\n")
        );
        assert_eq!(value["pages"], json!([1, 2, 3]));
    }

    #[test]
    fn assemble_lets_the_ocr_page_win_and_skips_empty_pages() {
        let text = text_of(app().assemble(&json!({
            "parts": [
                {"page": 2, "markdown": "text layer,"},
                {"page": 2, "markdown": "OCR wins"},
                {"page": 3, "markdown": "   "}
            ]
        })));
        let value: Value = serde_json::from_str(&text).expect("json");
        assert_eq!(value["markdown"], json!("OCR wins\n"));
        assert_eq!(value["pages"], json!([2]));
    }

    #[test]
    fn assemble_without_pages_is_an_error() {
        let text = error_of(app().assemble(&json!({"parts": []})));
        assert!(text.contains("parts"), "{text}");
        let text = error_of(app().assemble(&json!({"parts": [{"page": 1}]})));
        assert!(text.contains("markdown"), "{text}");
    }

    #[test]
    fn a_missing_path_is_a_clear_error() {
        let app = Anydoc {
            config: Config::default(),
            plugin_dir: None,
            data_dir: None,
            temp_dir: None,
        };
        let text = error_of(app.convert(&json!({})));
        assert!(text.contains("path"), "{text}");
    }

    #[test]
    fn a_document_over_max_bytes_is_refused_before_parsing() {
        let path = temp_path("big.csv");
        std::fs::write(&path, "x".repeat(4096)).expect("write");
        let config = Config {
            read_root: None,
            max_bytes: 1024,
        };
        let app = Anydoc {
            config,
            plugin_dir: None,
            data_dir: None,
            temp_dir: None,
        };
        let text = error_of(app.convert(&json!({"path": path.to_string_lossy()})));
        assert!(text.contains("max_bytes"), "{text}");
    }
}

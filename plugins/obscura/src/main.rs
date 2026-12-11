//! Obscura 离线镜像插件。
//!
//! 进程本身只做三件事：加载插件配置、接受能力调用、把抓取任务交给后台线程。
//! 页面渲染与截图在打包含进来的 Obscura 原生可执行文件里完成，宿主不需要
//! Python / Node 等解释器。
//!
//! `--check-config` 是 manifest 的 `configCheck` 入口：只读 `SVCD_CONFIG` 指向的
//! 候选文件，做类型与范围校验，不创建目录、不碰网络。

mod cdp;
mod config;
mod crawl;
mod download;
mod redirect;
mod screenshot;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use serde_json::{json, Value};
use svcd_plugin::{log_error, log_info, Context, Exit, Plugin, ToolOutcome};

use cdp::CdpScreenshotter;
use config::Config;
use crawl::fetch::ObscuraFetcher;
use crawl::{Job, JobState};

struct App {
    plugin_dir: PathBuf,
    data_dir: PathBuf,
    temp_dir: Option<PathBuf>,
    env_config: Option<PathBuf>,
    service_cancel: svcd_plugin::Cancel,
    jobs: VecDeque<Arc<Job>>,
    active: Option<Arc<Job>>,
}

impl App {
    fn new(context: &Context) -> Self {
        let plugin_dir = context
            .plugin_dir()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let data_dir = context
            .data_dir()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| plugin_dir.join("data"));
        Self {
            plugin_dir,
            data_dir,
            temp_dir: context.temp_dir().map(Path::to_path_buf),
            env_config: context.config_path().map(Path::to_path_buf),
            service_cancel: context.cancel(),
            jobs: VecDeque::new(),
            active: None,
        }
    }

    fn load_config(&self) -> Result<Config, String> {
        Config::load(&self.plugin_dir, self.env_config.as_deref())
    }

    fn parse_url(arguments: &Value, capability: &str) -> Result<url::Url, String> {
        let url_text = arguments.get("url").and_then(Value::as_str).unwrap_or("");
        if url_text.trim().is_empty() {
            return Err(format!("{capability} 需要 url"));
        }
        let url = url::Url::parse(url_text.trim()).map_err(|error| format!("网址无效: {error}"))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err("只支持 http / https 起始网址".to_string());
        }
        if url.host_str().is_none() {
            return Err("网址缺少主机名".to_string());
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err("网址不能内嵌用户名或密码".to_string());
        }
        Ok(url)
    }

    fn target(
        config: &Config,
        arguments: &Value,
        capability: &str,
    ) -> Result<(url::Url, u32), String> {
        let Some(depth) = arguments.get("depth").and_then(Value::as_u64) else {
            return Err(format!("{capability} 需要整数 depth"));
        };
        if !(1..=config.max_depth as u64).contains(&depth) {
            return Err(format!(
                "depth 必须在 1..={} 之间（配置 max_depth）",
                config.max_depth
            ));
        }
        let url = Self::parse_url(arguments, capability)?;
        Ok((url, depth as u32))
    }

    fn start_job(
        &mut self,
        url: &url::Url,
        depth: u32,
        config: &Config,
    ) -> Result<Arc<Job>, String> {
        if let Some(active) = &self.active {
            if active.snapshot().state == JobState::Running {
                return Err(format!("已有任务在运行: {}", active.id));
            }
        }
        let output_root = config.prepare_output_root(&self.data_dir)?;
        let binary = config.obscura_binary(&self.plugin_dir)?;
        let job_id = crawl::make_job_id(url.host_str().unwrap_or("site"));
        let mut output_dir = output_root.join(&job_id);
        let mut suffix = 2;
        while output_dir.exists() {
            output_dir = output_root.join(format!("{job_id}-{suffix}"));
            suffix += 1;
        }
        let job = Job::new(job_id, output_dir, config.clone(), url, depth);
        let fetcher = Arc::new(ObscuraFetcher::new(binary, config));
        let service_cancel = self.service_cancel.clone();
        let thread_job = Arc::clone(&job);
        let thread_config = config.clone();
        let thread_fetcher: Arc<dyn crawl::fetch::PageFetcher> = fetcher;
        let spawned = std::thread::Builder::new()
            .name(format!("obscura-{}", job.id))
            .spawn(move || {
                crawl::run(thread_job, thread_config, thread_fetcher, service_cancel);
            });
        if let Err(error) = spawned {
            log_error!("创建任务线程: {error}");
            return Err(format!("创建任务线程: {error}"));
        }
        self.jobs.push_back(Arc::clone(&job));
        self.active = Some(Arc::clone(&job));
        while self.jobs.len() > 20 {
            let removable = self
                .jobs
                .iter()
                .position(|candidate| candidate.snapshot().state != JobState::Running);
            match removable {
                Some(index) => {
                    self.jobs.remove(index);
                }
                None => break,
            }
        }
        Ok(job)
    }

    fn start(&mut self, arguments: &Value) -> ToolOutcome {
        let config = match self.load_config() {
            Ok(config) => config,
            Err(error) => return ToolOutcome::error(format!("配置不可用: {error}")),
        };
        let (url, depth) = match Self::target(&config, arguments, "crawl_start") {
            Ok(target) => target,
            Err(error) => return ToolOutcome::error(error),
        };
        match self.start_job(&url, depth, &config) {
            Ok(job) => json_outcome(&job.snapshot()),
            Err(error) => ToolOutcome::error(error),
        }
    }

    fn same_job(job: &Job, url: &url::Url, depth: u32) -> bool {
        let status = job.snapshot();
        status.depth == depth
            && url::Url::parse(&status.url)
                .ok()
                .map(|existing| {
                    crawl::urlmap::canonical(&existing) == crawl::urlmap::canonical(url)
                })
                .unwrap_or(false)
    }

    /// 对一个 URL 截图，返回 PNG 的绝对路径、宽高与字节数。
    ///
    /// `mode=viewport`（默认）只留第一屏，`full` 保留整页，`scroll` 按
    /// `height` 逐屏切、最多 `max_screens` 张。截图走临时 `obscura serve` 的
    /// CDP：视口宽度/高度由 `Emulation.setDeviceMetricsOverride` 设置，整页图
    /// 由 `captureBeyondViewport` 取得。
    fn screenshot(&mut self, arguments: &Value) -> ToolOutcome {
        let config = match self.load_config() {
            Ok(config) => config,
            Err(error) => return ToolOutcome::error(format!("配置不可用: {error}")),
        };
        let url = match Self::parse_url(arguments, "screenshot") {
            Ok(url) => url,
            Err(error) => return ToolOutcome::error(error),
        };
        let mode = arguments
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("viewport");
        let mode = match screenshot::Mode::parse(mode) {
            Ok(mode) => mode,
            Err(error) => return ToolOutcome::error(error),
        };
        let width = arguments
            .get("width")
            .and_then(Value::as_u64)
            .unwrap_or(1920);
        if !(320..=3840).contains(&width) {
            return ToolOutcome::error("width 必须在 320..=3840 之间");
        }
        let height = arguments
            .get("height")
            .and_then(Value::as_u64)
            .unwrap_or(1080);
        if !(200..=4320).contains(&height) {
            return ToolOutcome::error("height 必须在 200..=4320 之间");
        }
        let max_screens = arguments
            .get("max_screens")
            .and_then(Value::as_u64)
            .unwrap_or(3);
        if !(1..=20).contains(&max_screens) {
            return ToolOutcome::error("max_screens 必须在 1..=20 之间");
        }
        let output_root = match config.prepare_output_root(&self.data_dir) {
            Ok(root) => root,
            Err(error) => return ToolOutcome::error(error),
        };
        let binary = match config.obscura_binary(&self.plugin_dir) {
            Ok(binary) => binary,
            Err(error) => return ToolOutcome::error(error),
        };
        let font_dirs = match config.font_dir_paths(&self.plugin_dir) {
            Ok(font_dirs) => font_dirs,
            Err(error) => return ToolOutcome::error(error),
        };
        let directory = output_root.join("screenshots");
        if let Err(error) = std::fs::create_dir_all(&directory) {
            return ToolOutcome::error(format!("创建截图目录 {}: {error}", directory.display()));
        }
        let mut shot_config = config.clone();
        shot_config.page_timeout_secs = shot_config.page_timeout_secs.min(25);
        // Screenshots only need a rendered page, not a fully idle network.
        // `networkidle0` can spend 15+ seconds on a portal like aliyun.com
        // before the first screenshot; `load` plus `wait_secs` keeps the whole
        // call inside the host's 30s capability budget.
        shot_config.wait_until = "load".to_string();
        let font_list: Vec<String> = font_dirs
            .iter()
            .map(|dir| dir.to_string_lossy().into_owned())
            .collect();
        let screenshotter = CdpScreenshotter::new(binary, &shot_config, font_dirs);
        let slices = if mode == screenshot::Mode::Scroll {
            let shots = match screenshotter.capture_scroll(
                &url,
                width as u32,
                height as u32,
                max_screens as u32,
                &self.service_cancel,
            ) {
                Ok(shots) => shots,
                Err(error) => return ToolOutcome::error(format!("截图失败: {error}")),
            };
            shots
                .into_iter()
                .enumerate()
                .map(|(index, shot)| screenshot::Slice {
                    bytes: shot.bytes,
                    width: width as u32,
                    height: shot.height,
                    top: index as u32 * height as u32,
                })
                .collect()
        } else {
            let bytes = match screenshotter.capture(
                &url,
                width as u32,
                height as u32,
                mode.needs_full_page(),
                &self.service_cancel,
            ) {
                Ok(bytes) => bytes,
                Err(error) => return ToolOutcome::error(format!("截图失败: {error}")),
            };
            match screenshot::slice_png(
                &bytes,
                mode,
                width as u32,
                height as u32,
                max_screens as u32,
            ) {
                Ok(slices) => slices,
                Err(error) => return ToolOutcome::error(error),
            }
        };
        let host = url
            .host_str()
            .unwrap_or("site")
            .replace([':', '[', ']'], "-");
        let stamp = Utc::now().format("%Y%m%d-%H%M%S");
        let base = format!("{host}-{stamp}-{}", now_millis() % 1000);
        let multiple = slices.len() > 1;
        let mut files = Vec::with_capacity(slices.len());
        let mut meta = Vec::with_capacity(slices.len());
        let mut total = 0usize;
        for (index, slice) in slices.into_iter().enumerate() {
            let name = if multiple {
                format!("{base}-{:02}.png", index + 1)
            } else {
                format!("{base}.png")
            };
            let path = directory.join(name);
            if let Err(error) = std::fs::write(&path, &slice.bytes) {
                return ToolOutcome::error(format!("写入截图 {}: {error}", path.display()));
            }
            total += slice.bytes.len();
            files.push(path.to_string_lossy().into_owned());
            meta.push(json!({
                "file": path.to_string_lossy(),
                "width": slice.width,
                "height": slice.height,
                "top": slice.top,
            }));
        }
        let value = json!({
            "mode": mode.as_str(),
            "file": files.first().cloned().unwrap_or_default(),
            "files": files,
            "slices": meta,
            "width": meta.first().and_then(|m| m["width"].as_u64()).unwrap_or(0),
            "height": meta.first().and_then(|m| m["height"].as_u64()).unwrap_or(0),
            "screens": meta.len(),
            "bytes": total,
            "url": url.as_str(),
            "font_dirs": font_list,
        });
        ToolOutcome::text(value.to_string())
    }

    /// 给一个 URL 和层数，等抓取结束（最多 `sync_wait_secs`），返回输出目录里
    /// 全部文件的绝对路径。若等待超时仍返回当前文件，并把 `complete` 置为 false；
    /// 之后用同样的 URL/层数再调一次会复用同一个任务，不会重复抓取。
    ///
    /// 注意：能力调用在 SDK 里是串行的，这个调用等待期间其它能力调用会排队；
    /// 默认 15 秒，上限 25 秒，宿主单次调用约 30 秒。
    fn files(&mut self, arguments: &Value) -> ToolOutcome {
        let config = match self.load_config() {
            Ok(config) => config,
            Err(error) => return ToolOutcome::error(format!("配置不可用: {error}")),
        };
        let (url, depth) = match Self::target(&config, arguments, "crawl_files") {
            Ok(target) => target,
            Err(error) => return ToolOutcome::error(error),
        };
        let refresh = arguments
            .get("refresh")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut chosen: Option<Arc<Job>> = None;
        if let Some(active) = &self.active {
            if active.snapshot().state == JobState::Running {
                if refresh {
                    return ToolOutcome::error(format!(
                        "任务 {} 正在运行；refresh 需等它完成后再试",
                        active.id
                    ));
                }
                if !Self::same_job(active, &url, depth) {
                    return ToolOutcome::error(format!(
                        "已有其它任务在运行: {}；crawl_files 只能等待同 URL/层数的任务",
                        active.id
                    ));
                }
                chosen = Some(Arc::clone(active));
            }
        }
        if chosen.is_none() && !refresh {
            chosen = self
                .jobs
                .iter()
                .rev()
                .find(|job| Self::same_job(job, &url, depth))
                .cloned();
        }
        let job = match chosen {
            Some(job) => job,
            None => match self.start_job(&url, depth, &config) {
                Ok(job) => job,
                Err(error) => return ToolOutcome::error(error),
            },
        };

        let deadline = Instant::now() + Duration::from_secs(config.sync_wait_secs);
        loop {
            if job.snapshot().state != JobState::Running
                && job.finalized.load(std::sync::atomic::Ordering::SeqCst)
            {
                break;
            }
            if Instant::now() >= deadline || self.service_cancel.is_cancelled() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let status = job.snapshot();
        let complete = status.state != JobState::Running;
        let files = collect_files(&job.output_dir);
        let page_files = collect_page_files(&job.output_dir, &files);
        let value = json!({
            "job_id": status.job_id,
            "state": status.state,
            "complete": complete,
            "url": status.url,
            "final_url": status.final_url,
            "depth": status.depth,
            "output_dir": status.output_dir,
            "files": files,
            "page_files": page_files,
            "pages_saved": status.pages_saved,
            "pages_failed": status.pages_failed,
            "assets_saved": status.assets_saved,
            "bytes": status.bytes,
            "errors": status.errors,
        });
        ToolOutcome::text(value.to_string())
    }

    fn status(&self, arguments: &Value) -> ToolOutcome {
        let requested = arguments.get("job_id").and_then(Value::as_str);
        let job = match requested {
            Some(id) => self.jobs.iter().find(|job| job.id == id).cloned(),
            None => self.active.clone().or_else(|| self.jobs.back().cloned()),
        };
        match job {
            Some(job) => json_outcome(&job.snapshot()),
            None => match self.load_config() {
                Ok(config) => {
                    let preview = preview_output(&config, &self.data_dir);
                    let mut value = json!({
                        "state": "idle",
                        "config": config,
                        "output_root": preview,
                        "engine": config.obscura_path,
                    });
                    if let Some(last) = self.jobs.back() {
                        value["last"] =
                            serde_json::to_value(last.snapshot()).unwrap_or(Value::Null);
                    }
                    ToolOutcome::text(value.to_string())
                }
                Err(error) => ToolOutcome::text(
                    json!({
                        "state": "idle",
                        "config_error": error,
                    })
                    .to_string(),
                ),
            },
        }
    }

    /// 把已完成任务的输出目录打成 zip，交给宿主的 blob 下载接口。
    fn download_site(&mut self, arguments: &Value) -> ToolOutcome {
        let requested = arguments.get("job_id").and_then(Value::as_str);
        let job = match requested {
            Some(id) => self.jobs.iter().find(|job| job.id == id).cloned(),
            None => self.active.clone().or_else(|| self.jobs.back().cloned()),
        };
        let Some(job) = job else {
            return ToolOutcome::error("没有可下载的任务");
        };
        if job.snapshot().state == JobState::Running {
            return ToolOutcome::error("任务还在运行，完成后再下载");
        }
        let Some(temp) = self.temp_dir.as_deref() else {
            return ToolOutcome::error("宿主没有提供 SVCD_TEMP_DIR，无法生成下载包");
        };
        if !job.output_dir.is_dir() {
            return ToolOutcome::error(format!("输出目录不存在: {}", job.output_dir.display()));
        }
        let zip_dir = self.data_dir.join("tmp");
        let zip_path = match download::zip_directory(&job.output_dir, &zip_dir) {
            Ok(path) => path,
            Err(error) => return ToolOutcome::error(error),
        };
        let name = format!("{}.zip", job.id);
        match download::blob_from_path(temp, &zip_path, &name, "application/zip") {
            Ok(outcome) => outcome,
            Err(error) => ToolOutcome::error(format!("生成离线包: {error}")),
        }
    }

    /// 下载单张截图；多张时打成一个 `screenshots.zip`。只允许输出目录
    /// `screenshots/` 下的真实文件，避免把任意路径交给调用方。
    fn download_screenshots(&mut self, arguments: &Value) -> ToolOutcome {
        let Some(items) = arguments.get("files").and_then(Value::as_array) else {
            return ToolOutcome::error("download_screenshots 需要 files 数组");
        };
        if items.is_empty() {
            return ToolOutcome::error("files 不能为空");
        }
        let config = match self.load_config() {
            Ok(config) => config,
            Err(error) => return ToolOutcome::error(format!("配置不可用: {error}")),
        };
        let output_root = match config.prepare_output_root(&self.data_dir) {
            Ok(root) => root,
            Err(error) => return ToolOutcome::error(error),
        };
        let screenshots = output_root.join("screenshots");
        let canonical_root = match std::fs::canonicalize(&screenshots) {
            Ok(path) => path,
            Err(error) => {
                return ToolOutcome::error(format!(
                    "没有可下载的截图目录 {}: {error}",
                    screenshots.display()
                ));
            }
        };
        let Some(temp) = self.temp_dir.as_deref() else {
            return ToolOutcome::error("宿主没有提供 SVCD_TEMP_DIR，无法生成下载包");
        };
        let mut paths = Vec::with_capacity(items.len());
        for item in items {
            let Some(raw) = item.as_str() else {
                return ToolOutcome::error("files 里只能放路径字符串");
            };
            let path = match std::fs::canonicalize(raw) {
                Ok(path) => path,
                Err(error) => return ToolOutcome::error(format!("找不到截图 {raw}: {error}")),
            };
            if !path.starts_with(&canonical_root) || !path.is_file() {
                return ToolOutcome::error(format!("截图不在输出目录内: {raw}"));
            }
            paths.push(path);
        }
        if paths.len() == 1 {
            let name = paths[0]
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "screenshot.png".to_string());
            return match download::blob_from_path(temp, &paths[0], &name, "image/png") {
                Ok(outcome) => outcome,
                Err(error) => ToolOutcome::error(format!("生成截图下载: {error}")),
            };
        }
        let zip_dir = self.data_dir.join("tmp");
        let zip_path = match download::zip_files(&canonical_root, &paths, &zip_dir) {
            Ok(path) => path,
            Err(error) => return ToolOutcome::error(error),
        };
        match download::blob_from_path(temp, &zip_path, "screenshots.zip", "application/zip") {
            Ok(outcome) => outcome,
            Err(error) => ToolOutcome::error(format!("生成截图下载: {error}")),
        }
    }

    /// 清空保存位置下的所有截图与离线站点。
    ///
    /// 任务还在跑时拒绝：后台线程还在写文件，删一半会留下半套站点。
    fn clear(&mut self) -> ToolOutcome {
        if self
            .active
            .as_ref()
            .is_some_and(|job| job.snapshot().state == JobState::Running)
        {
            return ToolOutcome::error("任务正在运行，请先取消再清空");
        }
        let config = match self.load_config() {
            Ok(config) => config,
            Err(error) => return ToolOutcome::error(format!("配置不可用: {error}")),
        };
        let root = match config.prepare_output_root(&self.data_dir) {
            Ok(root) => root,
            Err(error) => return ToolOutcome::error(error),
        };
        let mut removed = 0usize;
        let mut errors = Vec::new();
        let entries = match std::fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(error) => {
                return ToolOutcome::error(format!("读取保存位置 {}: {error}", root.display()))
            }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let result = if path.is_dir() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
            match result {
                Ok(()) => removed += 1,
                Err(error) => errors.push(format!("{}: {error}", path.display())),
            }
        }
        // The saved sites are gone, so their job records must not keep pointing
        // at missing directories; the next status is idle.
        self.active = None;
        self.jobs.clear();
        json_outcome(&json!({
            "removed": removed,
            "path": root.to_string_lossy(),
            "errors": errors,
        }))
    }

    fn cancel(&self, arguments: &Value) -> ToolOutcome {
        let requested = arguments.get("job_id").and_then(Value::as_str);
        let job = match requested {
            Some(id) => self.jobs.iter().find(|job| job.id == id).cloned(),
            None => self.active.clone().or_else(|| self.jobs.back().cloned()),
        };
        let Some(job) = job else {
            return ToolOutcome::error("没有可取消的任务");
        };
        job.cancel.cancel();
        json_outcome(&job.snapshot())
    }
}

fn now_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0)
}

/// 页面文件优先从 `pages.json` 取（覆盖 .php 等非 HTML 扩展名）；读不到时
/// 退回按 HTML 后缀过滤。
fn collect_page_files(root: &Path, all: &[String]) -> Vec<String> {
    if let Ok(text) = std::fs::read_to_string(root.join("pages.json")) {
        if let Ok(entries) = serde_json::from_str::<Vec<Value>>(&text) {
            let pages: Vec<String> = entries
                .iter()
                .filter_map(|entry| entry.get("file").and_then(Value::as_str))
                .map(|file| root.join(file).to_string_lossy().into_owned())
                .collect();
            if !pages.is_empty() {
                return pages;
            }
        }
    }
    all.iter()
        .filter(|path| {
            let lower = path.to_ascii_lowercase();
            lower.ends_with(".html") || lower.ends_with(".htm") || lower.ends_with(".xhtml")
        })
        .cloned()
        .collect()
}

/// 输出目录里的全部普通文件，绝对路径、排序；不跟随符号链接。
fn collect_files(root: &Path) -> Vec<String> {
    fn walk(directory: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                walk(&path, out);
            } else if file_type.is_file() {
                out.push(path.to_string_lossy().into_owned());
            }
        }
    }
    let mut files = Vec::new();
    walk(root, &mut files);
    files.sort();
    files
}

fn preview_output(config: &Config, data_dir: &Path) -> String {
    let raw = config.output_root.trim();
    if raw.is_empty() {
        data_dir.join("mirrors").to_string_lossy().into_owned()
    } else {
        let path = Path::new(raw);
        if path.is_absolute() {
            raw.to_string()
        } else {
            data_dir.join(path).to_string_lossy().into_owned()
        }
    }
}

fn json_outcome<T: serde::Serialize>(value: &T) -> ToolOutcome {
    match serde_json::to_string(value) {
        Ok(text) => ToolOutcome::text(text),
        Err(error) => ToolOutcome::error(format!("序列化状态: {error}")),
    }
}

impl Plugin for App {
    const CAPABILITIES: &'static [&'static str] = &[
        "crawl_start",
        "crawl_status",
        "crawl_cancel",
        "crawl_files",
        "screenshot",
        "download_site",
        "download_screenshots",
        "clear",
    ];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            "crawl_start" => self.start(arguments),
            "crawl_status" => self.status(arguments),
            "crawl_cancel" => self.cancel(arguments),
            "crawl_files" => self.files(arguments),
            "screenshot" => self.screenshot(arguments),
            "download_site" => self.download_site(arguments),
            "download_screenshots" => self.download_screenshots(arguments),
            "clear" => self.clear(),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }

    fn status(&self) -> Option<String> {
        match &self.active {
            Some(job) => {
                let status = job.snapshot();
                Some(match status.state {
                    JobState::Running => format!(
                        "crawling {} pages={}/{}",
                        job.id, status.pages_saved, status.scheduled
                    ),
                    _ => format!("idle last={} saved={}", job.id, status.pages_saved),
                })
            }
            None => Some("idle".to_string()),
        }
    }
}

fn check_config() -> Result<(), String> {
    let plugin_dir = std::env::var_os("SVCD_PLUGIN_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let path = std::env::var_os("SVCD_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| plugin_dir.join("config"));
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("读取 {}: {error}", path.display()))?;
    let config: Config =
        serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    config.validate()?;
    Ok(())
}

fn main() -> Exit {
    if std::env::args().any(|argument| argument == "--check-config") {
        match check_config() {
            Ok(()) => std::process::exit(0),
            Err(error) => {
                eprintln!("配置无效: {error}");
                std::process::exit(1);
            }
        }
    }
    let context = Context::from_env();
    let app = App::new(&context);
    log_info!(
        "obscura plugin start dir={} data={}",
        app.plugin_dir.display(),
        app.data_dir.display()
    );
    svcd_plugin::serve(context, app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_capabilities_match_the_manifest() {
        let mut declared = svcd_plugin::declared_capabilities(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/package/manifest.json"
        ))
        .expect("read the manifest");
        declared.sort();
        let mut implemented: Vec<String> = App::CAPABILITIES
            .iter()
            .map(|name| name.to_string())
            .collect();
        implemented.sort();
        assert_eq!(
            declared, implemented,
            "manifest and code disagree on capabilities"
        );
    }

    #[test]
    fn manifest_config_files_exist() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("package");
        let manifest: Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("manifest.json")).expect("manifest"),
        )
        .expect("json");
        for key in ["config", "configSchema"] {
            let path = manifest[key].as_str().expect(key);
            assert!(root.join(path).is_file(), "{path} missing");
        }
        let config: Config = serde_json::from_str(
            &std::fs::read_to_string(root.join(manifest["config"].as_str().expect("config")))
                .expect("read config"),
        )
        .expect("parse config");
        config.validate().expect("valid config");
    }

    #[test]
    fn the_ui_is_present() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("package/payload/web");
        assert!(root.join("index.html").is_file());
        assert!(root.join("plugin-ui.mjs").is_file());
        let html = std::fs::read_to_string(root.join("index.html")).expect("index");
        assert!(html.contains("id=\"clear\""), "the UI needs a clear button");
        assert!(
            html.contains("icon.svg"),
            "the header must use the package icon"
        );
    }

    #[test]
    fn output_preview_is_absolute_for_relative_roots() {
        let config = Config::default();
        let preview = preview_output(&config, Path::new("/var/lib/svcd/plugins/obscura/data"));
        assert!(preview.ends_with("mirrors"));
        assert!(preview.starts_with("/var/lib"));
    }

    #[test]
    fn collect_files_are_absolute_and_sorted() {
        let dir = std::env::temp_dir().join(format!("obscura-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a")).expect("dir");
        std::fs::create_dir_all(dir.join("b")).expect("dir");
        std::fs::write(dir.join("b/z.html"), b"z").expect("file");
        std::fs::write(dir.join("a/index.html"), b"a").expect("file");
        let files = collect_files(&dir);
        assert_eq!(files.len(), 2);
        assert!(Path::new(&files[0]).is_absolute());
        assert!(files[0].replace('\\', "/").ends_with("a/index.html"));
        assert!(files[1].replace('\\', "/").ends_with("b/z.html"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn page_map_is_exported_for_tests() {
        use crate::crawl::urlmap::PageMap;
        let map = PageMap::new();
        let target = map.assign(&url::Url::parse("https://example.com/").expect("url"));
        assert_eq!(target.file.to_string_lossy(), "index.html");
    }
}

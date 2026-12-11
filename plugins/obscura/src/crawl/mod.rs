//! 抓取任务：单协调线程 + 固定数量工作线程。
//!
//! 协调线程独占 BFS 前沿（`frontier`），因此不需要“所有工作线程同时向有界
//! 队列写入”的死锁规避：只有协调线程会把新链接放进前沿。`queue_size` 是前沿
//! 长度上限，`threads` 是在飞页面数上限，`max_pages` 是本次任务的总页数上限。
//!
//! 页面链接不在抓取过程中改写：此时不知道后面的链接会不会成功保存。全部抓取
//! 结束后用最终的成功页面表做一次收尾改写，保证不会出现指向不存在本地文件的
//! 相对链接。

pub mod assets;
pub mod css;
pub mod fetch;
pub mod html;
pub mod urlmap;

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{SecondsFormat, Utc};
use serde::Serialize;
use url::Url;

use self::assets::{AssetFetcher, DiskAssets};
use self::fetch::PageFetcher;
use self::html::{PageRewrite, SavedPage};
use self::urlmap::{canonical, same_origin, PageMap};
use crate::config::{Config, MAX_PAGE_BYTES};
use svcd_plugin::{log_error, log_info, log_warn, Cancel};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, Serialize)]
pub struct JobError {
    pub url: String,
    pub error: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct JobStatus {
    pub job_id: String,
    pub state: JobState,
    pub url: String,
    /// 解析重定向后的实际起始 URL；没有跳转时为 None。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_url: Option<String>,
    pub depth: u32,
    pub output_dir: String,
    pub entry: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub pages_done: usize,
    pub pages_saved: usize,
    pub pages_failed: usize,
    pub queued: usize,
    pub in_flight: usize,
    pub scheduled: usize,
    pub dropped_links: usize,
    pub assets_saved: usize,
    pub assets_failed: usize,
    pub bytes: u64,
    pub current: Vec<String>,
    pub errors: Vec<JobError>,
    pub config: Config,
}

pub struct Job {
    pub id: String,
    pub cancel: Cancel,
    pub output_dir: PathBuf,
    pub status: Mutex<JobStatus>,
    /// `job.json` / 收尾文件已经落盘；`crawl_files` 用它避免在状态刚变
    /// 完成、文件还没写完时返回不完整列表。
    pub finalized: AtomicBool,
}

impl Job {
    pub fn new(
        id: String,
        output_dir: PathBuf,
        config: Config,
        url: &Url,
        depth: u32,
    ) -> Arc<Self> {
        let status = JobStatus {
            job_id: id.clone(),
            state: JobState::Running,
            url: url.to_string(),
            final_url: None,
            depth,
            output_dir: output_dir.to_string_lossy().into_owned(),
            entry: None,
            started_at: now(),
            finished_at: None,
            pages_done: 0,
            pages_saved: 0,
            pages_failed: 0,
            queued: 0,
            in_flight: 0,
            scheduled: 0,
            dropped_links: 0,
            assets_saved: 0,
            assets_failed: 0,
            bytes: 0,
            current: Vec::new(),
            errors: Vec::new(),
            config,
        };
        Arc::new(Self {
            id,
            cancel: Cancel::default(),
            output_dir,
            status: Mutex::new(status),
            finalized: AtomicBool::new(false),
        })
    }

    pub fn snapshot(&self) -> JobStatus {
        self.status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn update<F: FnOnce(&mut JobStatus)>(&self, change: F) {
        let mut status = self
            .status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        change(&mut status);
    }
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0)
}

pub fn make_job_id(host: &str) -> String {
    let host = host
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '.') {
                ch
            } else {
                '-'
            }
        })
        .collect::<String>();
    format!(
        "{}-{}-{}",
        host.trim_matches('-'),
        Utc::now().format("%Y%m%d-%H%M%S"),
        now_millis() % 1000
    )
}

#[derive(Clone)]
struct Task {
    url: Url,
    depth: u32,
    target: PathBuf,
}

struct Success {
    task: Task,
    page: PageRewrite,
}

struct Failure {
    task: Task,
    error: String,
}

type WorkerResult = Result<Success, Failure>;

pub fn run(job: Arc<Job>, config: Config, fetcher: Arc<dyn PageFetcher>, service_cancel: Cancel) {
    // 服务停止时把任务取消连接起来：工作线程只需要看 job.cancel。
    let monitor = {
        let service_cancel = service_cancel.clone();
        let job_cancel = job.cancel.clone();
        thread::Builder::new()
            .name("obscura-cancel".to_string())
            .spawn(move || {
                while !job_cancel.is_cancelled() {
                    if service_cancel.is_cancelled() {
                        job_cancel.cancel();
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            })
            .ok()
    };

    let started = Instant::now();
    log_info!(
        "job {} start {} depth={} threads={} queue={}",
        job.id,
        job.snapshot().url,
        job.snapshot().depth,
        config.threads,
        config.queue_size
    );
    if let Err(error) = fs::create_dir_all(&job.output_dir) {
        finish_with_error(
            &job,
            format!("创建输出目录 {}: {error}", job.output_dir.display()),
        );
        if let Some(monitor) = monitor {
            let _ = monitor.join();
        }
        return;
    }

    let requested_start = match Url::parse(&job.snapshot().url) {
        Ok(url) => url,
        Err(error) => {
            finish_with_error(&job, format!("起始 URL 无效: {error}"));
            if let Some(monitor) = monitor {
                let _ = monitor.join();
            }
            return;
        }
    };
    let start_url = match crate::redirect::resolve(
        &requested_start,
        Duration::from_secs(config.asset_timeout_secs.min(15)),
    ) {
        Ok(url) => url,
        Err(error) => {
            finish_with_error(&job, error);
            if let Some(monitor) = monitor {
                let _ = monitor.join();
            }
            return;
        }
    };
    if start_url != requested_start {
        log_info!(
            "job {} redirect {} -> {}",
            job.id,
            requested_start,
            start_url
        );
        job.update(|status| status.final_url = Some(start_url.to_string()));
    }
    let page_map = Arc::new(PageMap::new());
    let start_target = page_map.assign(&start_url);
    let disk = Arc::new(DiskAssets::new(
        job.output_dir.clone(),
        &config,
        job.cancel.clone(),
    ));
    let asset_for_page: Option<Arc<dyn AssetFetcher>> = if config.download_assets {
        Some(Arc::clone(&disk) as Arc<dyn AssetFetcher>)
    } else {
        None
    };

    let (task_tx, task_rx) = mpsc::channel::<Task>();
    let (result_tx, result_rx) = mpsc::channel::<WorkerResult>();
    let task_rx = Arc::new(Mutex::new(task_rx));
    let mut workers = Vec::new();
    for index in 0..config.threads {
        let task_rx = Arc::clone(&task_rx);
        let result_tx = result_tx.clone();
        let fetcher = Arc::clone(&fetcher);
        let assets = asset_for_page.clone();
        let cancel = job.cancel.clone();
        match thread::Builder::new()
            .name(format!("obscura-worker-{index}"))
            .spawn(move || worker_loop(task_rx, result_tx, fetcher, assets, cancel))
        {
            Ok(handle) => workers.push(handle),
            Err(error) => {
                finish_with_error(&job, format!("创建工作线程 {index}: {error}"));
                drop(task_tx);
                for handle in workers {
                    let _ = handle.join();
                }
                if let Some(monitor) = monitor {
                    let _ = monitor.join();
                }
                return;
            }
        }
    }
    drop(result_tx);

    let mut frontier: VecDeque<Task> = VecDeque::new();
    frontier.push_back(Task {
        url: start_url.clone(),
        depth: 0,
        target: start_target.file.clone(),
    });
    let mut seen: HashSet<String> = HashSet::new();
    seen.insert(canonical(&start_url).to_string());
    let mut scheduled = 1usize;
    let mut active = 0usize;
    let mut pages_done = 0usize;
    let mut pages_saved = 0usize;
    let mut pages_failed = 0usize;
    let mut dropped = 0usize;
    let mut assets_saved = 0usize;
    let mut assets_failed = 0usize;
    let mut saved: Vec<SavedPage> = Vec::new();
    let mut saved_urls: HashSet<String> = HashSet::new();
    let mut last_persist = Instant::now();

    job.update(|status| {
        status.queued = frontier.len();
        status.scheduled = scheduled;
    });

    'crawl: loop {
        if job.cancel.is_cancelled() {
            break;
        }
        while active < config.threads {
            let Some(task) = frontier.pop_front() else {
                break;
            };
            let url = task.url.to_string();
            if task_tx.send(task).is_err() {
                break 'crawl;
            }
            active += 1;
            job.update(|status| {
                status.queued = frontier.len();
                status.in_flight = active;
                status.current.push(url.clone());
            });
        }
        if active == 0 {
            if frontier.is_empty() {
                break;
            }
            continue;
        }
        match result_rx.recv_timeout(Duration::from_millis(200)) {
            Ok(Ok(success)) => {
                active = active.saturating_sub(1);
                pages_done += 1;
                let url = success.task.url.to_string();
                let page_size = success.page.html.len() as u64;
                if !disk.reserve_page(page_size) {
                    pages_failed += 1;
                    let error = "任务写入总量超过 max_total_mib".to_string();
                    record_error(&job, &url, &error);
                    job.update(|status| {
                        status.pages_done = pages_done;
                        status.pages_failed = pages_failed;
                        status.in_flight = active;
                        status.current.retain(|entry| entry != &url);
                    });
                    continue;
                }
                match write_page(&job.output_dir, &success.task.target, &success.page.html) {
                    Ok(()) => {
                        pages_saved += 1;
                        assets_saved += success.page.assets;
                        assets_failed += success.page.asset_failures;
                        saved_urls.insert(canonical(&success.task.url).to_string());
                        saved.push(SavedPage {
                            url: success.task.url.clone(),
                            file: success.task.target.clone(),
                            base: success.page.base.clone(),
                        });
                        enqueue(
                            &job,
                            &start_url,
                            &config,
                            &page_map,
                            &mut frontier,
                            &mut seen,
                            &mut scheduled,
                            &mut dropped,
                            &success,
                        );
                    }
                    Err(error) => {
                        pages_failed += 1;
                        record_error(&job, &url, &error);
                    }
                }
                job.update(|status| {
                    status.pages_done = pages_done;
                    status.pages_saved = pages_saved;
                    status.pages_failed = pages_failed;
                    status.queued = frontier.len();
                    status.in_flight = active;
                    status.scheduled = scheduled;
                    status.dropped_links = dropped;
                    status.assets_saved = assets_saved;
                    status.assets_failed = assets_failed;
                    status.bytes = disk.total_bytes();
                    status.current.retain(|entry| entry != &url);
                });
            }
            Ok(Err(failure)) => {
                active = active.saturating_sub(1);
                pages_done += 1;
                pages_failed += 1;
                let url = failure.task.url.to_string();
                record_error(&job, &url, &failure.error);
                job.update(|status| {
                    status.pages_done = pages_done;
                    status.pages_failed = pages_failed;
                    status.in_flight = active;
                    status.queued = frontier.len();
                    status.current.retain(|entry| entry != &url);
                });
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if last_persist.elapsed() >= Duration::from_secs(2) {
                    let _ = persist(&job);
                    last_persist = Instant::now();
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    // 收尾前先记录是否是用户/服务取消；下面为了唤醒工作线程会主动置位，
    // 不能再用 job.cancel 判断最终状态。
    let cancelled = job.cancel.is_cancelled() || service_cancel.is_cancelled();
    job.cancel.cancel();
    drop(task_tx);
    for handle in workers {
        let _ = handle.join();
    }
    if let Some(monitor) = monitor {
        let _ = monitor.join();
    }

    // 收尾：只对成功保存的页面做链接相对化。
    let saved_set = Arc::new(saved_urls.clone());
    for page in &saved {
        let path = job.output_dir.join(&page.file);
        let original = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                log_warn!("读回收尾页面 {}: {error}", path.display());
                continue;
            }
        };
        match html::rewrite_links(
            &original,
            page.clone(),
            Arc::clone(&page_map),
            Arc::clone(&saved_set),
        ) {
            Ok(rewritten) => {
                if let Err(error) = fs::write(&path, rewritten) {
                    log_warn!("写回收尾页面 {}: {error}", path.display());
                }
            }
            Err(error) => log_warn!("链接相对化 {}: {error}", page.url),
        }
    }

    let entry = saved
        .iter()
        .find(|page| canonical(&page.url) == canonical(&start_url))
        .map(|page| page.file.to_string_lossy().into_owned());
    if let Some(entry) = &entry {
        if entry != "index.html" {
            if let Err(error) = fs::write(
                job.output_dir.join("open.html"),
                html::open_page(Path::new(entry)),
            ) {
                log_warn!("写入 open.html: {error}");
            }
        }
    }
    if let Err(error) = write_pages_index(&job.output_dir, &saved) {
        log_warn!("写入 pages.json: {error}");
    }

    let state = if cancelled {
        JobState::Cancelled
    } else if pages_saved == 0 {
        JobState::Failed
    } else {
        JobState::Succeeded
    };
    job.update(|status| {
        status.state = state;
        status.entry = entry;
        status.finished_at = Some(now());
        status.pages_done = pages_done;
        status.pages_saved = pages_saved;
        status.pages_failed = pages_failed;
        status.queued = 0;
        status.in_flight = 0;
        status.bytes = disk.total_bytes();
        status.current.clear();
    });
    let _ = persist(&job);
    job.finalized.store(true, Ordering::SeqCst);
    log_info!(
        "job {} done saved={} failed={} assets={} in {:?}",
        job.id,
        pages_saved,
        pages_failed,
        assets_saved,
        started.elapsed()
    );
}

#[allow(clippy::too_many_arguments)]
fn enqueue(
    job: &Arc<Job>,
    start_url: &Url,
    config: &Config,
    page_map: &Arc<PageMap>,
    frontier: &mut VecDeque<Task>,
    seen: &mut HashSet<String>,
    scheduled: &mut usize,
    dropped: &mut usize,
    success: &Success,
) {
    if success.task.depth + 1 >= job.snapshot().depth {
        return;
    }
    for link in &success.page.links {
        if !same_origin(start_url, link) {
            continue;
        }
        let key = canonical(link).to_string();
        if seen.contains(&key) {
            continue;
        }
        if *scheduled >= config.max_pages {
            break;
        }
        if frontier.len() >= config.queue_size {
            *dropped += 1;
            continue;
        }
        seen.insert(key);
        *scheduled += 1;
        let target = page_map.assign(link);
        frontier.push_back(Task {
            url: link.clone(),
            depth: success.task.depth + 1,
            target: target.file,
        });
    }
}

fn worker_loop(
    task_rx: Arc<Mutex<Receiver<Task>>>,
    result_tx: Sender<WorkerResult>,
    fetcher: Arc<dyn PageFetcher>,
    assets: Option<Arc<dyn AssetFetcher>>,
    cancel: Cancel,
) {
    loop {
        let task = {
            let rx = task_rx
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match rx.recv() {
                Ok(task) => task,
                Err(_) => break,
            }
        };
        if cancel.is_cancelled() {
            break;
        }
        let html = match fetcher.fetch_page(&task.url, MAX_PAGE_BYTES, &cancel) {
            Ok(html) => html,
            Err(error) => {
                let _ = result_tx.send(Err(Failure { task, error }));
                continue;
            }
        };
        match html::rewrite_page(&html, &task.url, &task.target, assets.clone()) {
            Ok(page) => {
                let _ = result_tx.send(Ok(Success { task, page }));
            }
            Err(error) => {
                let _ = result_tx.send(Err(Failure { task, error }));
            }
        }
    }
}

fn record_error(job: &Arc<Job>, url: &str, error: &str) {
    log_warn!("{url}: {error}");
    job.update(|status| {
        if status.errors.len() < 50 {
            status.errors.push(JobError {
                url: url.to_string(),
                error: error.to_string(),
            });
        }
    });
}

fn write_page(root: &Path, relative: &Path, bytes: &[u8]) -> Result<(), String> {
    if relative
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(format!("不安全的页面路径: {}", relative.display()));
    }
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("创建 {}: {error}", parent.display()))?;
    }
    fs::write(&path, bytes).map_err(|error| format!("写入 {}: {error}", path.display()))
}

fn write_pages_index(root: &Path, saved: &[SavedPage]) -> Result<(), String> {
    let entries: Vec<_> = saved
        .iter()
        .map(|page| {
            serde_json::json!({
                "url": page.url.to_string(),
                "file": page.file.to_string_lossy(),
            })
        })
        .collect();
    write_atomic(
        &root.join("pages.json"),
        serde_json::to_vec_pretty(&entries)
            .map_err(|error| error.to_string())?
            .as_slice(),
    )
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temporary = path.with_extension(format!(
        "{}.tmp",
        path.extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("json")
    ));
    fs::write(&temporary, bytes)
        .map_err(|error| format!("写入 {}: {error}", temporary.display()))?;
    fs::rename(&temporary, path).map_err(|error| format!("提交 {}: {error}", path.display()))
}

fn persist(job: &Arc<Job>) -> Result<(), String> {
    let status = job.snapshot();
    let bytes = serde_json::to_vec_pretty(&status).map_err(|error| error.to_string())?;
    fs::create_dir_all(&job.output_dir)
        .map_err(|error| format!("创建 {}: {error}", job.output_dir.display()))?;
    write_atomic(&job.output_dir.join("job.json"), &bytes)
}

fn finish_with_error(job: &Arc<Job>, error: String) {
    log_error!("job {}: {error}", job.id);
    job.update(|status| {
        status.state = JobState::Failed;
        status.finished_at = Some(now());
        status.current.clear();
        if status.errors.len() < 50 {
            status.errors.push(JobError {
                url: status.url.clone(),
                error: error.clone(),
            });
        }
    });
    let _ = persist(job);
    job.finalized.store(true, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FakeFetcher {
        pages: HashMap<String, String>,
        delay: Duration,
        active: Arc<AtomicUsize>,
        max_active: Arc<AtomicUsize>,
    }

    impl PageFetcher for FakeFetcher {
        fn fetch_page(
            &self,
            url: &Url,
            _max_bytes: usize,
            _cancel: &Cancel,
        ) -> Result<Vec<u8>, String> {
            let now = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_active.fetch_max(now, Ordering::SeqCst);
            thread::sleep(self.delay);
            self.active.fetch_sub(1, Ordering::SeqCst);
            self.pages
                .get(url.as_str())
                .cloned()
                .map(String::into_bytes)
                .ok_or_else(|| format!("no page {url}"))
        }
    }

    fn temp_root(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "obscura-crawl-{name}-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let _ = fs::remove_dir_all(&path);
        path
    }

    fn config(temp: &Path) -> Config {
        Config {
            threads: 2,
            queue_size: 8,
            max_pages: 20,
            max_depth: 4,
            download_assets: false,
            output_root: temp.to_string_lossy().into_owned(),
            ..Config::default()
        }
    }

    #[test]
    fn crawls_depth_and_rewrites_links() {
        let temp = temp_root("basic");
        fs::create_dir_all(&temp).expect("temp");
        let pages = HashMap::from([
            (
                "https://example.com/".to_string(),
                r#"<a href="/a">a</a><a href="/b">b</a>"#.to_string(),
            ),
            (
                "https://example.com/a".to_string(),
                r#"<a href="/c">c</a>"#.to_string(),
            ),
            ("https://example.com/b".to_string(), "<p>b</p>".to_string()),
            ("https://example.com/c".to_string(), "<p>c</p>".to_string()),
        ]);
        let fetcher = Arc::new(FakeFetcher {
            pages,
            delay: Duration::ZERO,
            active: Arc::new(AtomicUsize::new(0)),
            max_active: Arc::new(AtomicUsize::new(0)),
        });
        let job = Job::new(
            "job".to_string(),
            temp.join("out"),
            config(&temp),
            &Url::parse("https://example.com/").unwrap(),
            3,
        );
        run(job.clone(), config(&temp), fetcher, Cancel::default());
        let status = job.snapshot();
        assert_eq!(status.pages_saved, 4, "{:?}", status.errors);
        assert_eq!(status.state, JobState::Succeeded);
        let index = fs::read_to_string(temp.join("out/index.html")).expect("index");
        assert!(index.contains("href=\"a/index.html\""));
        assert!(index.contains("href=\"b/index.html\""));
        let a = fs::read_to_string(temp.join("out/a/index.html")).expect("a");
        assert!(a.contains("href=\"../c/index.html\""));
    }

    #[test]
    fn honors_threads_and_max_pages() {
        let temp = temp_root("bounds");
        fs::create_dir_all(&temp).expect("temp");
        let mut pages = HashMap::new();
        pages.insert(
            "https://example.com/".to_string(),
            r#"<a href="/1">1</a>"#.to_string(),
        );
        for index in 1..10 {
            pages.insert(
                format!("https://example.com/{index}"),
                format!(r#"<a href="/{next}">next</a>"#, next = index + 1),
            );
        }
        let active = Arc::new(AtomicUsize::new(0));
        let max_active = Arc::new(AtomicUsize::new(0));
        let fetcher = Arc::new(FakeFetcher {
            pages,
            delay: Duration::from_millis(10),
            active: Arc::clone(&active),
            max_active: Arc::clone(&max_active),
        });
        let mut cfg = config(&temp);
        cfg.threads = 2;
        cfg.max_pages = 3;
        let job = Job::new(
            "job".to_string(),
            temp.join("out"),
            cfg.clone(),
            &Url::parse("https://example.com/").unwrap(),
            5,
        );
        run(job.clone(), cfg, fetcher, Cancel::default());
        let status = job.snapshot();
        assert_eq!(status.pages_saved, 3);
        assert!(max_active.load(Ordering::SeqCst) <= 2);
    }

    #[test]
    fn queue_bounds_and_dropped_links_are_reported() {
        let temp = temp_root("queue");
        fs::create_dir_all(&temp).expect("temp");
        let mut pages = HashMap::new();
        pages.insert(
            "https://example.com/".to_string(),
            (0..20)
                .map(|index| format!(r#"<a href="/{index}">x</a>"#))
                .collect::<String>(),
        );
        for index in 0..20 {
            pages.insert(
                format!("https://example.com/{index}"),
                "<p>x</p>".to_string(),
            );
        }
        let fetcher = Arc::new(FakeFetcher {
            pages,
            delay: Duration::from_millis(20),
            active: Arc::new(AtomicUsize::new(0)),
            max_active: Arc::new(AtomicUsize::new(0)),
        });
        let mut cfg = config(&temp);
        cfg.threads = 1;
        cfg.queue_size = 2;
        let job = Job::new(
            "job".to_string(),
            temp.join("out"),
            cfg.clone(),
            &Url::parse("https://example.com/").unwrap(),
            2,
        );
        run(job.clone(), cfg, fetcher, Cancel::default());
        let status = job.snapshot();
        assert!(status.dropped_links > 0, "{status:?}");
        assert!(status.pages_saved <= 3);
    }

    #[test]
    fn unknown_pages_are_left_absolute() {
        let temp = temp_root("unknown");
        fs::create_dir_all(&temp).expect("temp");
        let pages = HashMap::from([(
            "https://example.com/".to_string(),
            r#"<a href="/missing">missing</a>"#.to_string(),
        )]);
        let fetcher = Arc::new(FakeFetcher {
            pages,
            delay: Duration::ZERO,
            active: Arc::new(AtomicUsize::new(0)),
            max_active: Arc::new(AtomicUsize::new(0)),
        });
        let job = Job::new(
            "job".to_string(),
            temp.join("out"),
            config(&temp),
            &Url::parse("https://example.com/").unwrap(),
            2,
        );
        run(job.clone(), config(&temp), fetcher, Cancel::default());
        let index = fs::read_to_string(temp.join("out/index.html")).expect("index");
        assert!(index.contains("https://example.com/missing"));
    }

    #[test]
    fn assets_disabled_still_produces_html() {
        let temp = temp_root("assets");
        fs::create_dir_all(&temp).expect("temp");
        let pages = HashMap::from([(
            "https://example.com/".to_string(),
            r#"<img src="/x.png"><a href="/a">a</a>"#.to_string(),
        )]);
        let fetcher = Arc::new(FakeFetcher {
            pages,
            delay: Duration::ZERO,
            active: Arc::new(AtomicUsize::new(0)),
            max_active: Arc::new(AtomicUsize::new(0)),
        });
        let job = Job::new(
            "job".to_string(),
            temp.join("out"),
            config(&temp),
            &Url::parse("https://example.com/").unwrap(),
            1,
        );
        run(job.clone(), config(&temp), fetcher, Cancel::default());
        let index = fs::read_to_string(temp.join("out/index.html")).expect("index");
        assert!(index.contains("https://example.com/x.png"));
        assert_eq!(job.snapshot().pages_saved, 1);
    }

    #[test]
    fn job_json_is_written() {
        let temp = temp_root("json");
        fs::create_dir_all(&temp).expect("temp");
        let pages = HashMap::from([("https://example.com/".to_string(), "<p>ok</p>".to_string())]);
        let fetcher = Arc::new(FakeFetcher {
            pages,
            delay: Duration::ZERO,
            active: Arc::new(AtomicUsize::new(0)),
            max_active: Arc::new(AtomicUsize::new(0)),
        });
        let job = Job::new(
            "job".to_string(),
            temp.join("out"),
            config(&temp),
            &Url::parse("https://example.com/").unwrap(),
            1,
        );
        run(job.clone(), config(&temp), fetcher, Cancel::default());
        let value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(temp.join("out/job.json")).expect("job"))
                .expect("json");
        assert_eq!(value["state"], json!("succeeded"));
        assert_eq!(value["pages_saved"], json!(1));
    }
}

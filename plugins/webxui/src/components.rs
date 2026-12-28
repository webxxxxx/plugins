//! Shared plugin web/data roots.
//!
//! Built-in Svelte components live in `payload/web/svelte-kit` and are copied
//! into each standard project's `webxui/` tree; imported/UI-pack component
//! storage paths remain under the plugin data dir.

use std::path::{Path, PathBuf};

use svcd_plugin::Context;

pub const PACKAGE_FORMAT: &str = "webxui-component/1";

/// Where package web assets and per-plugin data live.
#[derive(Clone, Debug)]
pub struct Paths {
    pub web: PathBuf,
    pub data: PathBuf,
}

impl Paths {
    pub fn components_dir(&self) -> PathBuf {
        self.data.join("components")
    }
}

/// Resolve the two roots from the host environment, falling back to the
/// development tree so `--selftest` and `cargo test` work without a host.
pub fn resolve_paths(context: &Context) -> Result<Paths, String> {
    let web = context
        .plugin_dir()
        .map(|dir| dir.join("payload").join("web"))
        .filter(|dir| dir.is_dir())
        .or_else(exe_web_dir)
        .or_else(dev_web_dir)
        .ok_or_else(|| {
            "找不到组件目录：既没有 SVCD_PLUGIN_DIR/payload/web，也不在开发树里".to_string()
        })?;
    let data = context
        .data_dir()
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os("SVCD_DATA_DIR").map(PathBuf::from))
        .unwrap_or_else(dev_data_dir);
    Ok(Paths { web, data })
}

/// `--selftest` runs without a host; prefer the installed layout, then the
/// development tree.
pub fn resolve_paths_for_selftest() -> Result<Paths, String> {
    let web = exe_web_dir()
        .or_else(dev_web_dir)
        .ok_or_else(|| "找不到 payload/web；在插件目录里运行或先构建".to_string())?;
    Ok(Paths {
        web,
        data: std::env::var_os("SVCD_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(dev_data_dir),
    })
}

/// `<...>/payload/bin/webxui.exe` -> `<...>/payload/web`
fn exe_web_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let payload = exe.parent()?.parent()?;
    let web = payload.join("web");
    web.is_dir().then_some(web)
}

fn dev_web_dir() -> Option<PathBuf> {
    let web = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("package")
        .join("payload")
        .join("web");
    web.is_dir().then_some(web)
}

fn dev_data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(".dev-data")
}

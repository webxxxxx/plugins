//! Plugin web/data paths shared by the Svelte capabilities and workbench.

use std::path::{Path, PathBuf};

use svcd_plugin::Context;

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

pub fn resolve_paths(context: &Context) -> Result<Paths, String> {
    let web = context
        .plugin_dir()
        .map(|dir| dir.join("payload").join("web"))
        .filter(|dir| dir.is_dir())
        .or_else(exe_web_dir)
        .or_else(dev_web_dir)
        .ok_or_else(|| {
            "找不到插件 payload/web 目录：既没有 SVCD_PLUGIN_DIR/payload/web，也不在开发树里".to_string()
        })?;
    let data = context
        .data_dir()
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os("SVCD_DATA_DIR").map(PathBuf::from))
        .unwrap_or_else(dev_data_dir);
    Ok(Paths { web, data })
}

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

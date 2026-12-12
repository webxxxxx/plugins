//! PhotoCraft as a svcd plugin.
//!
//! The package is a bridge, not a reimplementation: it starts
//! `photocraft-cli mcp --headless` as a child process, speaks MCP over its
//! stdout/stdin, and exposes the PhotoCraft tools as capability calls.
//!
//! The child is the sandbox boundary. All file access is expressed as the
//! configured read/write roots passed on the command line; the plugin never
//! resolves document paths itself.

pub mod app;
pub mod config;
pub mod mcp;
pub mod project;

pub use app::Photocraft;

/// Capability names, in manifest order. The manifest test below keeps this
/// list and `package/manifest.json` from drifting.
pub const CAPABILITIES: &[&str] = &[
    "tools",
    "call",
    "command_list",
    "command_run",
    "command_batch",
    "doc_new",
    "doc_open",
    "doc_inspect",
    "doc_save",
    "doc_export",
    "doc_close",
    "doc_place",
    "render_preview",
    "session_list",
    "agent_folders",
    "jobs_list",
    "jobs_cancel",
    "batch",
];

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

        let mut implemented: Vec<String> =
            CAPABILITIES.iter().map(|name| name.to_string()).collect();
        implemented.sort();

        assert_eq!(
            declared, implemented,
            "manifest and code disagree on capabilities"
        );
    }
}

pub mod batch;
pub mod catalog;
pub mod exec;
pub mod host;
mod host_projects;
mod host_refs;
pub mod jobs;
pub mod mcp;
pub mod mcp_provider;
mod file_edit;
pub mod file;
mod glob_page;
pub mod grep;
pub mod note;
mod path;
pub mod plugin;
pub mod subagent;
pub mod suggest;

use std::sync::Arc;

use crate::tool::Tool;

pub(crate) fn builtin_tools() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(file::ReadFileTool),
        Arc::new(file::WriteFileTool),
        Arc::new(file::EditFileTool),
        Arc::new(grep::GrepTool),
        Arc::new(file::GlobTool),
        Arc::new(exec::ExecTool::new()),
        Arc::new(note::SessionNoteTool),
        Arc::new(suggest::SuggestNextStepsTool),
        Arc::new(batch::BatchTool),
    ]
}

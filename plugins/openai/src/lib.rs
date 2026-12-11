//! One-shot OpenAI client for the host-managed `openai` core package.
//!
//! The package is `modes: ["tool"]`: the host never supervises a process for
//! it. Each capability call execs `openai <capability>` once, writes the
//! arguments to stdin and reads the JSON result from stdout.

pub mod api;
pub mod config;

pub use api::CAPABILITIES;

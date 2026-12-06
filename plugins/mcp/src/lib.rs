//! MCP outbound client packaged as a host-managed core package.
//!
//! The package exposes two capabilities: mcp.tools lists an external MCP
//! server's tools (bounded TTL cache), mcp.call invokes one and projects the
//! result to the host's capability-value rule from ADR-0051.

pub mod app;
pub mod cache;
pub mod config;
pub mod error;
pub mod loopback;
pub mod project;
pub mod transport;

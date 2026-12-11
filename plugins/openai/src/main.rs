//! Entry point for the tool-only core package.
//!
//! The host runs one process per call:
//!
//! ```text
//! openai <capability>  < arguments.json  > result.json
//! openai --check-config
//! ```
//!
//! stdout carries the result (and, on failure, one readable line for the
//! caller); every diagnostic also goes to stderr. Nothing is written to stdout
//! before the call finishes.

use std::env;
use std::io::{self, Read};
use std::process::ExitCode;

use openai::api::Api;
use openai::config::{self, Config};
use openai::CAPABILITIES;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--check-config") {
        return check_config();
    }
    let Some(capability) = args.first() else {
        eprintln!("openai: usage: openai <capability> (or --check-config)");
        return ExitCode::from(2);
    };
    if !CAPABILITIES.contains(&capability.as_str()) {
        eprintln!(
            "openai: unknown capability {capability}; expected one of: {}",
            CAPABILITIES.join(", ")
        );
        return ExitCode::from(2);
    }
    match call(capability) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let line = format!("openai.{capability}: {error}");
            // The host includes a hook's stdout in the failure detail; stderr
            // goes to `<id>-hooks.log` for the full context.
            println!("{line}");
            eprintln!("openai: {line}");
            ExitCode::FAILURE
        }
    }
}

fn call(capability: &str) -> Result<(), String> {
    let config = Config::load(config::config_path().as_deref())?;
    let api = Api::new(config)?;
    let mut input = String::new();
    io::stdin()
        .read_to_string(&mut input)
        .map_err(|error| format!("cannot read arguments: {error}"))?;
    let arguments = if input.trim().is_empty() {
        serde_json::Value::Object(Default::default())
    } else {
        serde_json::from_str(&input).map_err(|error| format!("arguments are not JSON: {error}"))?
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("cannot start the async runtime: {error}"))?;
    let result = runtime.block_on(api.call(capability, &arguments))?;
    let text = serde_json::to_string(&result)
        .map_err(|error| format!("cannot encode the result: {error}"))?;
    println!("{text}");
    Ok(())
}

/// The host points `SVCD_CONFIG` at the candidate before replacing the live
/// config. A missing candidate is a failure: falling back to the live file
/// would let a missing file pass.
fn check_config() -> ExitCode {
    let Some(path) = env::var("SVCD_CONFIG")
        .ok()
        .filter(|value| !value.is_empty())
    else {
        eprintln!("openai: no config to check: SVCD_CONFIG is unset");
        return ExitCode::FAILURE;
    };
    let result = std::fs::read_to_string(&path)
        .map_err(|error| format!("{path}: {error}"))
        .and_then(|text| config::parse(&text).map_err(|error| format!("{path}: {error}")));
    match result {
        Ok(config) => {
            println!("{path}: {}", config.summary());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("openai: {error}");
            ExitCode::FAILURE
        }
    }
}

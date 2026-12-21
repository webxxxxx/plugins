use super::*;

pub(super) fn optional_session_id(
    object: &serde_json::Map<String, Value>,
) -> Result<Option<SessionId>, String> {
    match object.get("session_id") {
        None => Ok(None),
        Some(value) => {
            let raw = value
                .as_str()
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| "session_id must be a non-empty string".to_string())?;
            Ok(Some(parse_session_id(raw)?))
        }
    }
}


pub(super) fn job_id_argument(arguments: &Value) -> Result<String, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    for key in object.keys() {
        if key != "id" {
            return Err(format!("unknown argument: {key}"));
        }
    }
    object
        .get("id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| "id must be a non-empty string".to_string())
}


pub(super) const DEFAULT_PROJECT_NAME: &str = "default";


pub(super) const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

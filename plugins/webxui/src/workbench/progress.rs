//! 进度/阶段/门投影（票 07）：全部从工作区工件、Decision、票据与发布元数据
//! 派生，不另存事实。

use std::fs;

use serde_json::{json, Value};

use super::decisions::counts as decision_counts;
use super::store::{
    current_revision, project, require_complex, require_string, scratch_dir, Project,
};
use super::tasks::Workbench;
use super::tracker;

fn has_artifact(project: &Project, kind: &str) -> bool {
    scratch_dir(project)
        .join("artifacts")
        .join(format!("{kind}.json"))
        .is_file()
}

fn has_release_metadata(project: &Project) -> bool {
    let dir = project.workspace.join("releases");
    fs::read_dir(&dir)
        .map(|entries| {
            entries.flatten().any(|entry| {
                let path = entry.path();
                path.extension().and_then(|ext| ext.to_str()) == Some("json")
            })
        })
        .unwrap_or(false)
}

pub fn progress_get(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let snapshot = tracker::snapshot(workbench, &project)?;
    let fast_mode = project.fast_mode;
    let spec_present = if fast_mode {
        // 极速模式的 spec 写在需求专属 effort 下，不是项目 slug 的旧单 effort。
        snapshot
            .get("efforts")
            .and_then(Value::as_array)
            .is_some_and(|efforts| {
                efforts
                    .iter()
                    .any(|effort| effort.get("spec").is_some_and(Value::is_object))
            })
    } else {
        tracker::spec_doc(&snapshot, &project).is_some()
    };
    let tickets = tracker::ticket_rows_all_efforts(&snapshot);
    let total = tickets.len();
    let prototype_done =
        project.skips_prototype() || super::prototype::has_confirmation(&project);
    let artifacts = json!({
        "requirement": has_artifact(&project, "requirement"),
        "spec": spec_present,
        "prototype": prototype_done,
        "dev": has_artifact(&project, "dev"),
        "release": has_artifact(&project, "release"),
    });
    let ticket_count = |status: &str| {
        tickets
            .iter()
            .filter(|row| row.get("status").and_then(Value::as_str) == Some(status))
            .count()
    };
    let done = ticket_count("done");
    let decisions = decision_counts(&project)?;
    let release_metadata = has_release_metadata(&project);
    let requirement_done = if fast_mode {
        spec_present && total > 0
    } else {
        artifacts["requirement"] == json!(true)
            && artifacts["spec"] == json!(true)
            && total > 0
    };
    let development_done = artifacts["dev"] == json!(true) || (total > 0 && done == total);
    let release_done = artifacts["release"] == json!(true) || release_metadata;
    let stages = [
        ("requirement", requirement_done),
        ("prototype", prototype_done),
        ("development", development_done),
        ("release", release_done),
    ];
    let mut current_stage = "released";
    for (stage, done) in stages {
        if !done {
            current_stage = stage;
            break;
        }
    }
    Ok(json!({
        "project_id": project.id,
        "kind": project.kind,
        "revision": current_revision(&project.workspace),
        "current_stage": current_stage,
        "stages": stages
            .iter()
            .map(|(stage, done)| json!({ "id": stage, "done": done }))
            .collect::<Vec<_>>(),
        "gates": {
            "G1": requirement_done,
            "G2": prototype_done,
            "G3": development_done,
            "G4": release_done,
        },
        "artifacts": artifacts,
        "fast_mode": fast_mode,
        "decisions": decisions,
        "tickets": {
            "total": total,
            "done": done,
            "doing": ticket_count("doing"),
            "blocked": ticket_count("blocked"),
            "todo": ticket_count("todo"),
            "all_done": total > 0 && done == total,
        },
        "release_metadata": release_metadata,
    }))
}

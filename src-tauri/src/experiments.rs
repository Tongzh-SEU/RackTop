use crate::collector;
use crate::models::{
    AiDispatchRequest, ExperimentJob, ExperimentJobDraft, ExperimentRunnerConfig,
    ExperimentScanResult, ExperimentScanSource, ExperimentTickReport, ProjectGpuAllocation,
    Snapshot,
};
use crate::storage::Database;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::process::Command;
use tokio::time::{Duration, timeout};
use uuid::Uuid;

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestFile {
    #[serde(default)]
    experiments: Vec<ManifestExperiment>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestExperiment {
    #[serde(default)]
    id: Option<String>,
    name: String,
    #[serde(default)]
    script_path: Option<String>,
    #[serde(default)]
    working_directory: Option<String>,
    command: String,
    #[serde(default)]
    env: HashMap<String, String>,
    #[serde(default)]
    execution_target: Option<String>,
    #[serde(default)]
    server_id: Option<String>,
    #[serde(default)]
    gpu_indices: Vec<u32>,
    #[serde(default)]
    gpu_count: Option<u32>,
    #[serde(default)]
    use_project_allocations: Option<bool>,
    #[serde(default)]
    priority: Option<i32>,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    max_retries: Option<u32>,
    #[serde(default)]
    ai_on_failure: Option<bool>,
    #[serde(default)]
    ai_provider_id: Option<String>,
}

#[derive(Debug, Default)]
struct ScriptHeaderMeta {
    name: Option<String>,
    source_key: Option<String>,
    command: Option<String>,
    working_directory: Option<String>,
    server_id: Option<String>,
    gpu_count: Option<u32>,
    gpu_indices: Vec<u32>,
    priority: Option<i32>,
    depends_on: Vec<String>,
    max_retries: Option<u32>,
    ai_on_failure: Option<bool>,
    use_project_allocations: Option<bool>,
}

fn parse_script_header(content: &str) -> ScriptHeaderMeta {
    let mut meta = ScriptHeaderMeta::default();
    for line in content.lines().take(40) {
        let trimmed = line.trim();
        let Some(rest) = trimmed
            .strip_prefix("# @racktop ")
            .or_else(|| trimmed.strip_prefix("#@racktop "))
        else {
            continue;
        };
        let Some((key, raw_value)) = rest.split_once(':') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = raw_value.trim();
        if value.is_empty() {
            continue;
        }
        match key.as_str() {
            "name" => meta.name = Some(value.to_string()),
            "id" | "key" => meta.source_key = Some(value.to_string()),
            "command" => meta.command = Some(value.to_string()),
            "workdir" | "working_directory" | "cwd" => {
                meta.working_directory = Some(value.to_string())
            }
            "server" | "server_id" => meta.server_id = Some(value.to_string()),
            "gpu_count" | "gpus" => {
                if let Ok(parsed) = value.parse::<u32>() {
                    meta.gpu_count = Some(parsed);
                }
            }
            "gpu_indices" => {
                meta.gpu_indices = value
                    .split(',')
                    .filter_map(|part| part.trim().parse::<u32>().ok())
                    .collect();
            }
            "priority" => {
                if let Ok(parsed) = value.parse::<i32>() {
                    meta.priority = Some(parsed);
                }
            }
            "depends_on" | "depends" => {
                meta.depends_on = value
                    .split(',')
                    .map(|part| part.trim().to_string())
                    .filter(|part| !part.is_empty())
                    .collect();
            }
            "max_retries" | "retries" => {
                if let Ok(parsed) = value.parse::<u32>() {
                    meta.max_retries = Some(parsed);
                }
            }
            "ai_on_failure" => {
                meta.ai_on_failure = match value.to_ascii_lowercase().as_str() {
                    "true" | "1" | "yes" => Some(true),
                    "false" | "0" | "no" => Some(false),
                    _ => None,
                };
            }
            "use_project_allocations" => {
                meta.use_project_allocations = match value.to_ascii_lowercase().as_str() {
                    "true" | "1" | "yes" => Some(true),
                    "false" | "0" | "no" => Some(false),
                    _ => None,
                };
            }
            _ => {}
        }
    }
    meta
}

fn pattern_matches(filename: &str, pattern: &str) -> bool {
    let patterns: Vec<&str> = pattern
        .split([',', ';'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .collect();
    if patterns.is_empty() {
        return true;
    }
    patterns.iter().any(|rule| wildcard_match(rule, filename))
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(star) = star_idx {
            pi = star + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn parse_manifest_json(
    content: &str,
    source: &ExperimentScanSource,
    base_dir: &str,
    file_label: &str,
) -> Result<Vec<ExperimentJobDraft>, String> {
    let items: Vec<ManifestExperiment> = if let Ok(wrapped) =
        serde_json::from_str::<ManifestFile>(content)
        && !wrapped.experiments.is_empty()
    {
        wrapped.experiments
    } else if let Ok(array) = serde_json::from_str::<Vec<ManifestExperiment>>(content) {
        array
    } else {
        serde_json::from_str::<ManifestFile>(content)
            .map(|wrapped| wrapped.experiments)
            .map_err(|error| format!("解析实验清单 {file_label} 失败：{error}"))?
    };

    let mut drafts = Vec::new();
    for (index, item) in items.into_iter().enumerate() {
        let source_key = item
            .id
            .clone()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| format!("{file_label}#{index}"));
        let gpu_count = item.gpu_count.unwrap_or_else(|| {
            if !item.gpu_indices.is_empty() {
                item.gpu_indices.len() as u32
            } else {
                source.default_gpu_count
            }
        });
        drafts.push(ExperimentJobDraft {
            id: None,
            project_id: source.project_id.clone(),
            source_id: Some(source.id.clone()),
            source_key: Some(source_key),
            name: item.name,
            script_path: item.script_path,
            working_directory: item
                .working_directory
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| base_dir.to_string()),
            command: item.command,
            env: item.env,
            execution_target: item
                .execution_target
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| source.execution_target.clone()),
            server_id: item.server_id.or_else(|| source.server_id.clone()),
            gpu_indices: item.gpu_indices,
            gpu_count,
            use_project_allocations: item
                .use_project_allocations
                .unwrap_or(source.use_project_allocations),
            priority: item.priority.unwrap_or(100),
            depends_on: item.depends_on,
            status: Some("queued".into()),
            max_retries: item.max_retries.unwrap_or(0),
            ai_on_failure: item.ai_on_failure.unwrap_or(source.ai_on_failure),
            ai_provider_id: item.ai_provider_id,
        });
    }
    Ok(drafts)
}

fn draft_from_script(
    source: &ExperimentScanSource,
    base_dir: &str,
    filename: &str,
    full_path: &str,
    content: &str,
) -> ExperimentJobDraft {
    let meta = parse_script_header(content);
    let default_command = if filename.ends_with(".py") {
        format!("python3 {}", shell_quote(full_path))
    } else {
        format!("sh {}", shell_quote(full_path))
    };
    let gpu_count = meta.gpu_count.unwrap_or_else(|| {
        if !meta.gpu_indices.is_empty() {
            meta.gpu_indices.len() as u32
        } else {
            source.default_gpu_count
        }
    });
    let default_name = Path::new(filename)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(filename)
        .to_string();
    ExperimentJobDraft {
        id: None,
        project_id: source.project_id.clone(),
        source_id: Some(source.id.clone()),
        source_key: Some(meta.source_key.unwrap_or_else(|| filename.to_string())),
        name: meta.name.unwrap_or(default_name),
        script_path: Some(full_path.to_string()),
        working_directory: meta
            .working_directory
            .unwrap_or_else(|| base_dir.to_string()),
        command: meta.command.unwrap_or(default_command),
        env: HashMap::new(),
        execution_target: source.execution_target.clone(),
        server_id: meta.server_id.or_else(|| source.server_id.clone()),
        gpu_indices: meta.gpu_indices,
        gpu_count,
        use_project_allocations: meta
            .use_project_allocations
            .unwrap_or(source.use_project_allocations),
        priority: meta.priority.unwrap_or(100),
        depends_on: meta.depends_on,
        status: Some("queued".into()),
        max_retries: meta.max_retries.unwrap_or(0),
        ai_on_failure: meta.ai_on_failure.unwrap_or(source.ai_on_failure),
        ai_provider_id: None,
    }
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

fn expand_local_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from(trimmed));
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(trimmed)
}

fn scan_local_source(
    source: &ExperimentScanSource,
) -> Result<(Vec<ExperimentJobDraft>, Vec<String>), String> {
    let target = expand_local_path(&source.path);
    if !target.exists() {
        return Err(format!("本地实验路径不存在：{}", target.display()));
    }
    let mut drafts = Vec::new();
    let mut errors = Vec::new();

    if target.is_file() {
        let filename = target
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("experiment");
        let base_dir = target
            .parent()
            .map(|parent| parent.to_string_lossy().to_string())
            .unwrap_or_else(|| ".".into());
        let content = std::fs::read_to_string(&target)
            .map_err(|error| format!("无法读取文件 {}：{error}", target.display()))?;
        if filename.ends_with(".json") {
            drafts.extend(parse_manifest_json(&content, source, &base_dir, filename)?);
        } else {
            drafts.push(draft_from_script(
                source,
                &base_dir,
                filename,
                &target.to_string_lossy(),
                &content,
            ));
        }
        return Ok((drafts, errors));
    }

    let base_dir = target.to_string_lossy().to_string();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&target)
        .map_err(|error| format!("无法扫描目录 {}：{error}", target.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    entries.sort();

    for path in entries {
        let Some(filename) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if filename.starts_with('.') {
            continue;
        }
        if !pattern_matches(filename, &source.pattern) {
            continue;
        }
        match std::fs::read_to_string(&path) {
            Ok(content) => {
                if filename.ends_with(".json") {
                    match parse_manifest_json(&content, source, &base_dir, filename) {
                        Ok(items) => drafts.extend(items),
                        Err(error) => errors.push(error),
                    }
                } else {
                    drafts.push(draft_from_script(
                        source,
                        &base_dir,
                        filename,
                        &path.to_string_lossy(),
                        &content,
                    ));
                }
            }
            Err(error) => errors.push(format!("无法读取 {}：{error}", path.display())),
        }
    }

    Ok((drafts, errors))
}

async fn scan_remote_ssh_source(
    database: &Database,
    source: &ExperimentScanSource,
) -> Result<(Vec<ExperimentJobDraft>, Vec<String>), String> {
    let server_id = source
        .server_id
        .as_deref()
        .ok_or("远端 SSH 扫描源缺少服务器配置")?;
    let server = database.get_server(server_id)?;
    let password = if server.auth_method == "password" {
        database.get_password(server_id, false).unwrap_or(None)
    } else {
        None
    };

    let encoded_path = STANDARD.encode(source.path.trim());
    let script = format!(
        r#"set -eu
decode_b64() {{ printf '%s' "$1" | base64 -d 2>/dev/null || printf '%s' "$1" | base64 --decode; }}
target="$(decode_b64 '{encoded_path}')"
case "$target" in '~') target="$HOME" ;; '~/'*) target="$HOME/${{target#\~/}}" ;; esac
if [ ! -e "$target" ]; then printf '__RACKTOP_SCAN_MISSING__\n'; exit 44; fi
if [ -f "$target" ]; then
  b64="$(base64 < "$target" | tr -d '\n')"
  printf '__RACKTOP_FILE__\t%s\t%s\t%s\n' "$(basename "$target")" "$target" "$b64"
  exit 0
fi
for item in "$target"/*; do
  [ -f "$item" ] || continue
  name="$(basename "$item")"
  case "$name" in
    *.json) b64="$(base64 < "$item" | tr -d '\n')" ;;
    *) b64="$(head -n 40 "$item" | base64 | tr -d '\n')" ;;
  esac
  printf '__RACKTOP_FILE__\t%s\t%s\t%s\n' "$name" "$item" "$b64"
done
"#
    );

    let (mut command, target) = collector::configured_ssh_command(&server, password.as_deref())?;
    command
        .arg(target)
        .arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = timeout(Duration::from_secs(15), command.output())
        .await
        .map_err(|_| "远端实验目录扫描超时（15 秒）".to_string())?
        .map_err(|error| format!("无法启动系统 ssh：{error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if stdout.contains("__RACKTOP_SCAN_MISSING__") {
        return Err(format!("远端实验路径不存在：{}", source.path));
    }
    if !output.status.success() {
        return Err(collector::classify_ssh_error(
            String::from_utf8_lossy(&output.stderr).trim(),
        ));
    }

    let base_dir = source.path.trim().to_string();
    let mut drafts = Vec::new();
    let mut errors = Vec::new();

    for line in stdout.lines() {
        let Some(rest) = line.strip_prefix("__RACKTOP_FILE__\t") else {
            continue;
        };
        let mut parts = rest.splitn(3, '\t');
        let (Some(filename), Some(full_path), Some(b64)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if !pattern_matches(filename, &source.pattern) {
            continue;
        }
        let content = match STANDARD.decode(b64.trim()) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).to_string(),
            Err(error) => {
                errors.push(format!("解码远端文件 {filename} 失败：{error}"));
                continue;
            }
        };
        if filename.ends_with(".json") {
            match parse_manifest_json(&content, source, &base_dir, filename) {
                Ok(items) => drafts.extend(items),
                Err(error) => errors.push(error),
            }
        } else {
            drafts.push(draft_from_script(
                source, &base_dir, filename, full_path, &content,
            ));
        }
    }

    Ok((drafts, errors))
}

pub async fn scan_source(
    database: &Database,
    source_id: &str,
) -> Result<ExperimentScanResult, String> {
    let source = database
        .list_experiment_scan_sources()?
        .into_iter()
        .find(|item| item.id == source_id)
        .ok_or_else(|| format!("实验扫描源不存在：{source_id}"))?;
    let scanned_at = now_unix();

    let scan_outcome = if source.source_type == "local_dir" {
        scan_local_source(&source)
    } else {
        scan_remote_ssh_source(database, &source).await
    };

    let (drafts, mut errors) = match scan_outcome {
        Ok(value) => value,
        Err(error) => {
            let _ = database.update_experiment_scan_source_status(
                &source.id,
                scanned_at,
                Some(&error),
            );
            return Err(error);
        }
    };

    let discovered_count = drafts.len();
    let mut created_count = 0usize;
    let mut skipped_existing_count = 0usize;
    let mut created_jobs = Vec::new();

    for draft in drafts {
        if let Some(ref key) = draft.source_key {
            if database
                .find_experiment_by_source_key(&source.id, key)?
                .is_some()
            {
                skipped_existing_count += 1;
                continue;
            }
        }
        match database.save_experiment_job(draft) {
            Ok(job) => {
                created_count += 1;
                created_jobs.push(job);
            }
            Err(error) => errors.push(error),
        }
    }

    let last_error = (!errors.is_empty()).then(|| errors.join("；"));
    let _ = database.update_experiment_scan_source_status(
        &source.id,
        scanned_at,
        last_error.as_deref(),
    );

    Ok(ExperimentScanResult {
        source_id: source.id,
        discovered_count,
        created_count,
        skipped_existing_count,
        jobs: created_jobs,
        errors,
    })
}

fn local_run_dir(database: &Database, run_id: &str) -> PathBuf {
    database.data_dir().join("experiment-runs").join(run_id)
}

async fn launch_local_sandbox_run(
    database: &Database,
    job: &ExperimentJob,
    run_id: &str,
    gpu_indices: &[u32],
) -> Result<(u32, String), String> {
    let run_dir = local_run_dir(database, run_id);
    std::fs::create_dir_all(&run_dir).map_err(|error| error.to_string())?;
    let workdir = expand_local_path(&job.working_directory);
    if !workdir.is_dir() {
        return Err(format!("本地沙箱工作目录不存在：{}", workdir.display()));
    }

    let output_log = run_dir.join("output.log");
    let exit_file = run_dir.join("exit-code");
    let pid_file = run_dir.join("pid");
    let launch_script = run_dir.join("launch.sh");

    let gpu_csv = gpu_indices
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");

    let mut script = String::from("#!/bin/sh\n");
    script.push_str(&format!(
        "export CUDA_VISIBLE_DEVICES={}\n",
        shell_quote(&gpu_csv)
    ));
    script.push_str(&format!(
        "export RACKTOP_EXPERIMENT_ID={}\n",
        shell_quote(&job.id)
    ));
    script.push_str(&format!(
        "export RACKTOP_RUN_ID={}\n",
        shell_quote(run_id)
    ));
    if let Some(ref server_id) = job.server_id {
        script.push_str(&format!(
            "export RACKTOP_SERVER_ID={}\n",
            shell_quote(server_id)
        ));
    }
    if let Some(ref project_id) = job.project_id {
        script.push_str(&format!(
            "export RACKTOP_PROJECT_ID={}\n",
            shell_quote(project_id)
        ));
    }
    for (key, value) in &job.env {
        if !key.is_empty()
            && key
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        {
            script.push_str(&format!("export {key}={}\n", shell_quote(value)));
        }
    }
    script.push_str(&format!("{}\n", job.command));
    script.push_str(&format!(
        "exit_code=$?\nprintf '%s' \"$exit_code\" > {}\nexit \"$exit_code\"\n",
        shell_quote(&exit_file.to_string_lossy())
    ));

    std::fs::write(&launch_script, script).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&launch_script, std::fs::Permissions::from_mode(0o700));
    }
    let _ = std::fs::remove_file(&exit_file);

    let log_file = std::fs::File::create(&output_log).map_err(|error| error.to_string())?;
    let log_file_err = log_file.try_clone().map_err(|error| error.to_string())?;

    let child = Command::new("sh")
        .arg(&launch_script)
        .current_dir(&workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_file))
        .stderr(Stdio::from(log_file_err))
        .spawn()
        .map_err(|error| format!("无法在本地沙箱启动实验：{error}"))?;
    let pid = child.id().unwrap_or(0);
    let _ = std::fs::write(&pid_file, pid.to_string());
    // Reap the child in the background so it never becomes a zombie.
    tokio::spawn(async move {
        let mut child = child;
        let _ = child.wait().await;
    });

    Ok((pid, output_log.to_string_lossy().to_string()))
}

fn local_sandbox_status(database: &Database, run_id: &str, pid: Option<u32>) -> (String, Option<i32>) {
    let run_dir = local_run_dir(database, run_id);
    let exit_file = run_dir.join("exit-code");
    if let Ok(content) = std::fs::read_to_string(&exit_file) {
        if let Ok(code) = content.trim().parse::<i32>() {
            return ("exited".into(), Some(code));
        }
    }
    #[cfg(unix)]
    if let Some(pid) = pid.filter(|value| *value > 1) {
        let alive = std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
        if alive {
            return ("running".into(), None);
        }
    }
    #[cfg(not(unix))]
    let _ = pid;
    // Double-check exit-code in case the process just finished between checks.
    if let Ok(content) = std::fs::read_to_string(&exit_file) {
        if let Ok(code) = content.trim().parse::<i32>() {
            return ("exited".into(), Some(code));
        }
    }
    ("unknown".into(), None)
}

fn read_local_sandbox_log(database: &Database, run_id: &str, max_lines: usize) -> Result<String, String> {
    let output_log = local_run_dir(database, run_id).join("output.log");
    if !output_log.exists() {
        return Ok(String::new());
    }
    let content = std::fs::read_to_string(&output_log).map_err(|error| error.to_string())?;
    let lines: Vec<&str> = content.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    Ok(lines[start..].join("\n"))
}

pub async fn read_experiment_log(
    database: &Database,
    job_id: &str,
    lines: u32,
) -> Result<String, String> {
    let job = database.get_experiment_job(job_id)?;
    let Some(run_id) = job.run_id.as_deref() else {
        return Ok(job.last_log_excerpt.unwrap_or_default());
    };
    if job.execution_target == "local_sandbox" {
        return read_local_sandbox_log(database, run_id, lines.clamp(20, 1000) as usize);
    }
    let Some(server_id) = job.server_id.as_deref() else {
        return Ok(job.last_log_excerpt.unwrap_or_default());
    };
    let server = database.get_server(server_id)?;
    let password = if server.auth_method == "password" {
        database.get_password(server_id, false).unwrap_or(None)
    } else {
        None
    };
    collector::read_managed_run_log(&server, password.as_deref(), run_id, lines).await
}

fn dependencies_satisfied(job: &ExperimentJob, all_jobs: &[ExperimentJob]) -> bool {
    if job.depends_on.is_empty() {
        return true;
    }
    job.depends_on.iter().all(|dep| {
        all_jobs.iter().any(|candidate| {
            candidate.status == "completed"
                && (candidate.id == *dep
                    || candidate.source_key.as_deref() == Some(dep.as_str())
                    || candidate.name == *dep)
        })
    })
}

fn snapshot_gpu_busy(snapshot: &Snapshot, gpu_index: u32) -> bool {
    let Some(gpu) = snapshot.gpus.iter().find(|item| item.index == gpu_index) else {
        return false;
    };
    if gpu.memory_total_mb <= 0.0 {
        return true;
    }
    let used_ratio = gpu.memory_used_mb / gpu.memory_total_mb;
    used_ratio > 0.15 || gpu.utilization > 20.0
}

fn resolve_placement(
    job: &ExperimentJob,
    all_jobs: &[ExperimentJob],
    allocations: &[ProjectGpuAllocation],
    snapshots: &HashMap<String, Snapshot>,
) -> Option<(Option<String>, Vec<u32>)> {
    let mut busy_slots: HashSet<(String, u32)> = HashSet::new();
    for running in all_jobs.iter().filter(|item| item.status == "running") {
        if let Some(ref sid) = running.server_id {
            for &gpu_idx in &running.gpu_indices {
                busy_slots.insert((sid.clone(), gpu_idx));
            }
        }
    }

    // CPU-only job needs no GPU placement.
    if job.gpu_count == 0 && job.gpu_indices.is_empty() {
        return Some((job.server_id.clone(), Vec::new()));
    }

    // 1. Pinned server + explicit GPU indices.
    if let Some(ref server_id) = job.server_id {
        if !job.gpu_indices.is_empty() {
            let all_free = job
                .gpu_indices
                .iter()
                .all(|&idx| !busy_slots.contains(&(server_id.clone(), idx)));
            if all_free {
                return Some((Some(server_id.clone()), job.gpu_indices.clone()));
            }
            return None;
        }
    }

    let needed = job.gpu_count.max(1) as usize;

    // 2. Project-allocated GPUs (strictly honored when use_project_allocations is true).
    if job.use_project_allocations {
        if let Some(ref project_id) = job.project_id {
            let project_allocs: Vec<&ProjectGpuAllocation> = allocations
                .iter()
                .filter(|alloc| {
                    alloc.status == "active"
                        && alloc.project_id == *project_id
                        && job
                            .server_id
                            .as_deref()
                            .is_none_or(|sid| alloc.server_id == sid)
                })
                .collect();
            if !project_allocs.is_empty() {
                let mut by_server: HashMap<&str, Vec<&ProjectGpuAllocation>> = HashMap::new();
                for alloc in project_allocs {
                    by_server.entry(&alloc.server_id).or_default().push(alloc);
                }
                let mut servers: Vec<(&str, Vec<&ProjectGpuAllocation>)> =
                    by_server.into_iter().collect();
                servers.sort_by(|left, right| {
                    let lp = left.1.iter().map(|a| a.priority).max().unwrap_or(0);
                    let rp = right.1.iter().map(|a| a.priority).max().unwrap_or(0);
                    rp.cmp(&lp).then_with(|| left.0.cmp(right.0))
                });
                for (server_id, mut server_allocs) in servers {
                    server_allocs.sort_by(|a, b| {
                        b.priority
                            .cmp(&a.priority)
                            .then_with(|| a.gpu_index.cmp(&b.gpu_index))
                    });
                    let free_indices: Vec<u32> = server_allocs
                        .iter()
                        .map(|alloc| alloc.gpu_index)
                        .filter(|&idx| !busy_slots.contains(&(server_id.to_string(), idx)))
                        .filter(|&idx| {
                            job.execution_target == "local_sandbox"
                                || snapshots
                                    .get(server_id)
                                    .is_none_or(|snap| !snapshot_gpu_busy(snap, idx))
                        })
                        .collect();
                    if free_indices.len() >= needed {
                        return Some((
                            Some(server_id.to_string()),
                            free_indices.into_iter().take(needed).collect(),
                        ));
                    }
                }
                // Project has explicit allocations, so do not steal cards outside its allocation.
                return None;
            }
        }
    }

    // 3. Fallback: pick idle GPUs from latest snapshots, excluding GPUs exclusively allocated to other projects.
    let exclusive_other: HashSet<(String, u32)> = allocations
        .iter()
        .filter(|alloc| {
            alloc.status == "active"
                && alloc.mode == "exclusive"
                && job
                    .project_id
                    .as_deref()
                    .is_none_or(|pid| alloc.project_id != pid)
        })
        .map(|alloc| (alloc.server_id.clone(), alloc.gpu_index))
        .collect();

    let mut candidate_servers: Vec<&Snapshot> = snapshots
        .values()
        .filter(|snap| {
            job.server_id
                .as_deref()
                .is_none_or(|sid| snap.server_id == sid)
        })
        .collect();
    candidate_servers.sort_by(|a, b| a.server_id.cmp(&b.server_id));

    for snap in candidate_servers {
        let free_indices: Vec<u32> = snap
            .gpus
            .iter()
            .filter(|gpu| {
                !busy_slots.contains(&(snap.server_id.clone(), gpu.index))
                    && !exclusive_other.contains(&(snap.server_id.clone(), gpu.index))
                    && (job.execution_target == "local_sandbox"
                        || !snapshot_gpu_busy(snap, gpu.index))
            })
            .map(|gpu| gpu.index)
            .collect();
        if free_indices.len() >= needed {
            return Some((
                Some(snap.server_id.clone()),
                free_indices.into_iter().take(needed).collect(),
            ));
        }
    }

    // In local_sandbox mode without any snapshot/allocation, allow running with logical indices 0..needed.
    if job.execution_target == "local_sandbox" {
        return Some((job.server_id.clone(), (0..needed as u32).collect()));
    }

    None
}

async fn start_experiment_job(
    database: &Database,
    job: &mut ExperimentJob,
    server_id: Option<String>,
    gpu_indices: Vec<u32>,
) -> Result<(), String> {
    let run_id = format!("exp-{}", Uuid::new_v4().simple());
    let now = now_unix();
    job.server_id = server_id.clone();
    job.gpu_indices = gpu_indices.clone();

    if job.execution_target == "local_sandbox" {
        let (pid, log_path) = launch_local_sandbox_run(database, job, &run_id, &gpu_indices).await?;
        job.status = "running".into();
        job.run_id = Some(run_id);
        job.pid = Some(pid);
        job.log_path = Some(log_path);
        job.started_at = Some(now);
        job.finished_at = None;
        job.exit_code = None;
        job.error_message = None;
        job.updated_at = now;
        database.persist_experiment_job(job)?;
        return Ok(());
    }

    let sid = server_id
        .as_deref()
        .ok_or("SSH 实验缺少可执行的目标服务器")?;
    let server = database.get_server(sid)?;
    let password = if server.auth_method == "password" {
        database.get_password(sid, false).unwrap_or(None)
    } else {
        None
    };
    let snapshot_vendor = database
        .list_latest_snapshots()
        .ok()
        .and_then(|list| {
            list.into_iter()
                .find(|snap| snap.server_id == sid)
                .map(|snap| snap.accelerator_vendor)
        })
        .unwrap_or_else(|| "nvidia".into());
    let mut full_command = String::new();
    for (key, value) in &job.env {
        if !key.is_empty()
            && key
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        {
            full_command.push_str(&format!("export {key}={}; ", shell_quote(value)));
        }
    }
    full_command.push_str(&job.command);

    let launched = collector::launch_managed_run(
        &server,
        password.as_deref(),
        &run_id,
        &job.working_directory,
        &full_command,
        &gpu_indices,
        None,
        &snapshot_vendor,
    )
    .await?;

    job.status = "running".into();
    job.run_id = Some(run_id);
    job.pid = Some(launched.pid);
    job.log_path = Some(launched.log_path);
    job.started_at = Some(now);
    job.finished_at = None;
    job.exit_code = None;
    job.error_message = None;
    job.updated_at = now;
    database.persist_experiment_job(job)?;
    Ok(())
}

pub async fn control_experiment_job(
    database: &Database,
    job_id: &str,
    action: &str,
) -> Result<ExperimentJob, String> {
    let mut job = database.get_experiment_job(job_id)?;
    let now = now_unix();
    match action {
        "pause" => {
            if job.status == "queued" {
                job.status = "paused".into();
                job.updated_at = now;
                database.persist_experiment_job(&job)?;
            } else {
                return Err("只能暂停处于排队状态的实验".into());
            }
        }
        "resume" | "retry" | "requeue" => {
            job.status = "queued".into();
            job.error_message = None;
            job.exit_code = None;
            job.finished_at = None;
            if action == "retry" {
                job.retry_count = 0;
            }
            job.updated_at = now;
            database.persist_experiment_job(&job)?;
        }
        "cancel" | "stop" => {
            if job.status == "running" {
                if let Some(pid) = job.pid.filter(|value| *value > 1) {
                    if job.execution_target == "local_sandbox" {
                        #[cfg(unix)]
                        {
                            let _ = std::process::Command::new("kill")
                                .args(["-TERM", &pid.to_string()])
                                .status();
                        }
                    } else if let Some(ref sid) = job.server_id {
                        if let Ok(server) = database.get_server(sid) {
                            let password = if server.auth_method == "password" {
                                database.get_password(sid, false).unwrap_or(None)
                            } else {
                                None
                            };
                            let _ = collector::terminate_process_tree(
                                &server,
                                password.as_deref(),
                                pid,
                            )
                            .await;
                        }
                    }
                }
            }
            job.status = "cancelled".into();
            job.finished_at = Some(now);
            job.updated_at = now;
            database.persist_experiment_job(&job)?;
        }
        "start_now" => {
            if job.status == "running" {
                return Ok(job);
            }
            let all_jobs = database.list_experiment_jobs(None, None)?;
            let allocations = database.list_project_gpu_allocations(None, None, Some("active"))?;
            let snapshots: HashMap<String, Snapshot> = database
                .list_latest_snapshots()?
                .into_iter()
                .map(|snap| (snap.server_id.clone(), snap))
                .collect();
            let Some((server_id, gpu_indices)) =
                resolve_placement(&job, &all_jobs, &allocations, &snapshots)
            else {
                return Err("当前没有满足该实验显卡分配或显存要求的空闲 GPU".into());
            };
            start_experiment_job(database, &mut job, server_id, gpu_indices).await?;
        }
        _ => return Err(format!("不支持的实验控制动作：{action}")),
    }
    Ok(job)
}

pub async fn tick_once(
    database: &Database,
    include_scan: bool,
    allow_ai_escalation: bool,
) -> Result<ExperimentTickReport, String> {
    let mut report = ExperimentTickReport::default();
    let config = database.get_experiment_runner_config()?;

    // 1. Scan enabled sources for newly dropped experiment scripts / manifests.
    if include_scan {
        let sources = database.list_experiment_scan_sources()?;
        for source in sources.into_iter().filter(|item| item.enabled) {
            report.scanned_sources += 1;
            match scan_source(database, &source.id).await {
                Ok(result) => {
                    report.newly_discovered += result.created_count;
                    report.errors.extend(result.errors);
                }
                Err(error) => report.errors.push(format!("扫描 {} 失败：{error}", source.name)),
            }
        }
    }

    // 2. Poll running experiments and handle completions / retries / AI escalation.
    let jobs = database.list_experiment_jobs(None, None)?;
    let now = now_unix();

    for mut job in jobs.into_iter().filter(|item| item.status == "running") {
        let Some(run_id) = job.run_id.clone() else {
            continue;
        };
        let (remote_state, exit_code) = if job.execution_target == "local_sandbox" {
            local_sandbox_status(database, &run_id, job.pid)
        } else if let (Some(server_id), Some(pid)) = (job.server_id.as_deref(), job.pid) {
            match database.get_server(server_id) {
                Ok(server) => {
                    let password = if server.auth_method == "password" {
                        database.get_password(server_id, false).unwrap_or(None)
                    } else {
                        None
                    };
                    match collector::managed_run_status(&server, password.as_deref(), &run_id, pid)
                        .await
                    {
                        Ok(status) => (status.status, status.exit_code),
                        Err(error) => {
                            report.errors.push(format!(
                                "检查实验 {} 状态失败：{error}",
                                job.name
                            ));
                            continue;
                        }
                    }
                }
                Err(error) => {
                    report.errors.push(error);
                    continue;
                }
            }
        } else {
            ("unknown".into(), None)
        };

        if remote_state == "running" {
            continue;
        }

        let log_excerpt = read_experiment_log(database, &job.id, 60)
            .await
            .ok()
            .filter(|text| !text.trim().is_empty());
        job.last_log_excerpt = log_excerpt.clone();
        job.exit_code = exit_code;
        job.updated_at = now;

        if remote_state == "exited" && exit_code == Some(0) {
            job.status = "completed".into();
            job.finished_at = Some(now);
            job.error_message = None;
            database.persist_experiment_job(&job)?;
            report.completed_jobs.push(job.id.clone());
            continue;
        }

        let failure_reason = match exit_code {
            Some(code) => format!("实验退出码非零（exit_code={code}）"),
            None => "实验进程已不在远端运行且未记录正常退出码".into(),
        };

        if job.retry_count < job.max_retries {
            job.retry_count += 1;
            job.status = "queued".into();
            job.error_message = Some(format!(
                "{failure_reason}，已自动重新排队（第 {}/{} 次重试）",
                job.retry_count, job.max_retries
            ));
            database.persist_experiment_job(&job)?;
            report.retried_jobs.push(job.id.clone());
            continue;
        }

        let should_escalate = allow_ai_escalation && job.ai_on_failure && config.auto_escalate_to_ai;
        job.status = if should_escalate {
            "needs_ai".into()
        } else {
            "failed".into()
        };
        job.finished_at = Some(now);
        job.error_message = Some(failure_reason.clone());
        database.persist_experiment_job(&job)?;
        report.failed_jobs.push(job.id.clone());

        if should_escalate {
            let prompt = format!(
                "实验任务“{}”（ID: {}）执行失败：{failure_reason}。\n命令：{}\n工作目录：{}\n目标服务器：{:?}，GPU：{:?}\n最近日志：\n{}\n\n请诊断失败原因，检查显卡分配与实验队列状态，并在合适时给出修复建议或调整安排。",
                job.name,
                job.id,
                job.command,
                job.working_directory,
                job.server_id,
                job.gpu_indices,
                log_excerpt
                    .as_deref()
                    .unwrap_or("（无日志输出）")
            );
            let provider_id = job
                .ai_provider_id
                .clone()
                .or_else(|| config.default_ai_provider_id.clone());
            match crate::ai_manager::dispatch_ai_task(
                database,
                AiDispatchRequest {
                    provider_id,
                    prompt,
                    trigger: Some("experiment_failure".into()),
                    execution_mode: Some("execute".into()),
                    project_id: job.project_id.clone(),
                    experiment_id: Some(job.id.clone()),
                    max_tool_rounds: Some(4),
                },
                0,
            )
            .await
            {
                Ok(task) => {
                    job.ai_task_id = Some(task.id.clone());
                    job.ai_diagnosis = task.response_text.clone().or(task.error.clone());
                    job.updated_at = now_unix();
                    let _ = database.persist_experiment_job(&job);
                    report.ai_escalated_jobs.push(job.id.clone());
                }
                Err(error) => {
                    job.ai_diagnosis = Some(format!("自动唤起 AI 失败：{error}"));
                    job.updated_at = now_unix();
                    let _ = database.persist_experiment_job(&job);
                    report
                        .errors
                        .push(format!("实验 {} 唤起 AI 失败：{error}", job.name));
                }
            }
        }
    }

    // 3. Dispatch eligible queued experiments seamlessly onto available / allocated GPUs.
    let mut all_jobs = database.list_experiment_jobs(None, None)?;
    let allocations = database.list_project_gpu_allocations(None, None, Some("active"))?;
    let snapshots: HashMap<String, Snapshot> = database
        .list_latest_snapshots()?
        .into_iter()
        .map(|snap| (snap.server_id.clone(), snap))
        .collect();

    let mut running_count = all_jobs
        .iter()
        .filter(|item| item.status == "running")
        .count();

    let queued_ids: Vec<String> = all_jobs
        .iter()
        .filter(|item| item.status == "queued")
        .map(|item| item.id.clone())
        .collect();

    for job_id in queued_ids {
        if running_count >= config.max_concurrent_runs as usize {
            break;
        }
        let Some(index) = all_jobs.iter().position(|item| item.id == job_id) else {
            continue;
        };
        if !dependencies_satisfied(&all_jobs[index], &all_jobs) {
            report.blocked_jobs.push(job_id);
            continue;
        }
        let Some((server_id, gpu_indices)) =
            resolve_placement(&all_jobs[index], &all_jobs, &allocations, &snapshots)
        else {
            report.blocked_jobs.push(job_id);
            continue;
        };
        let mut job = all_jobs[index].clone();
        match start_experiment_job(database, &mut job, server_id, gpu_indices).await {
            Ok(()) => {
                all_jobs[index] = job;
                running_count += 1;
                report.started_jobs.push(job_id);
            }
            Err(error) => {
                job.error_message = Some(error.clone());
                job.updated_at = now_unix();
                let _ = database.persist_experiment_job(&job);
                report
                    .errors
                    .push(format!("启动实验 {} 失败：{error}", job.name));
            }
        }
    }

    Ok(report)
}

pub struct ExperimentRunnerHandle {
    running: Arc<AtomicBool>,
    tick_lock: Arc<tokio::sync::Mutex<()>>,
}

impl Default for ExperimentRunnerHandle {
    fn default() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            tick_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }
}

impl ExperimentRunnerHandle {
    pub fn spawn_background(&self, database: Arc<Database>) {
        if self.running.swap(true, Ordering::AcqRel) {
            return;
        }
        let running = self.running.clone();
        let tick_lock = self.tick_lock.clone();
        tauri::async_runtime::spawn(async move {
            let mut last_scan_at: i64 = 0;
            while running.load(Ordering::Acquire) {
                let config = database
                    .get_experiment_runner_config()
                    .unwrap_or_else(|_| ExperimentRunnerConfig::default());
                if config.enabled {
                    let now = now_unix();
                    let should_scan = now - last_scan_at >= config.scan_interval_seconds as i64;
                    if let Ok(_guard) = tick_lock.try_lock() {
                        if should_scan {
                            last_scan_at = now;
                        }
                        let _ = tick_once(&database, should_scan, true).await;
                    }
                }
                let sleep_seconds = config.poll_interval_seconds.clamp(2, 60);
                tokio::time::sleep(Duration::from_secs(sleep_seconds)).await;
            }
        });
    }

    pub async fn tick_now(
        &self,
        database: &Database,
        include_scan: bool,
    ) -> Result<ExperimentTickReport, String> {
        let _guard = self.tick_lock.lock().await;
        tick_once(database, include_scan, true).await
    }
}

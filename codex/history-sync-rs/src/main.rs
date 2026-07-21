use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::fs::{self, File, FileTimes, OpenOptions, Permissions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    id: String,
    path: PathBuf,
    source: String,
}

#[derive(Debug, Serialize)]
struct ResultEntry {
    id: String,
    path: PathBuf,
    original_provider: String,
    changed: bool,
    original_line_number: Option<usize>,
    original_line: Option<String>,
}

#[derive(Debug, Serialize)]
struct Report {
    ok: bool,
    results: Vec<ResultEntry>,
    error: Option<String>,
}

#[derive(Debug)]
struct ChangedFile {
    entry: ManifestEntry,
    original_line_number: usize,
    original_line: String,
    original_provider: String,
    original_len: u64,
    original_modified: SystemTime,
    original_accessed: SystemTime,
    original_mode: u32,
}

struct TempPath(PathBuf);

impl Drop for TempPath {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn usage() -> ! {
    eprintln!("usage: codex-history-sync --manifest PATH --target-provider PROVIDER [--workers N]");
    std::process::exit(2);
}

fn arg_value(args: &[String], name: &str) -> Option<String> {
    args.windows(2).find(|pair| pair[0] == name).map(|pair| pair[1].clone())
}

fn now_suffix() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()
}

fn first_session_meta(path: &Path, id: &str, source: &str) -> Result<(usize, String, String), String> {
    let file = File::open(path).map_err(|e| format!("{}: open failed: {e}", path.display()))?;
    let mut reader = BufReader::new(file);
    let mut index = 0usize;
    loop {
        let mut bytes = Vec::new();
        if reader.read_until(b'\n', &mut bytes).map_err(|e| format!("{}: read failed: {e}", path.display()))? == 0 {
            break;
        }
        index += 1;
        let line = String::from_utf8(bytes).map_err(|e| format!("{}:{index}: invalid UTF-8: {e}", path.display()))?;
        if line.trim().is_empty() { continue; }
        let value: Value = serde_json::from_str(line.trim_end_matches(['\r', '\n']))
            .map_err(|e| format!("{}:{index}: invalid JSON: {e}", path.display()))?;
        if value.get("type").and_then(Value::as_str) != Some("session_meta") {
            return Err(format!("{}:{index}: first event is not session_meta", path.display()));
        }
        let payload = value.get("payload").and_then(Value::as_object)
            .ok_or_else(|| format!("{}:{index}: session_meta payload is missing", path.display()))?;
        if payload.get("id").and_then(Value::as_str) != Some(id) {
            return Err(format!("{}:{index}: thread id mismatch", path.display()));
        }
        if payload.get("source").and_then(Value::as_str) != Some(source) {
            return Err(format!("{}:{index}: source mismatch", path.display()));
        }
        let provider = payload.get("model_provider").and_then(Value::as_str).unwrap_or("").to_string();
        return Ok((index, line, provider));
    }
    Err(format!("{}: rollout is empty", path.display()))
}

fn replacement_line(original: &str, target: &str) -> Result<String, String> {
    let mut value: Value = serde_json::from_str(original).map_err(|e| format!("invalid session_meta JSON: {e}"))?;
    let payload = value.get_mut("payload").and_then(Value::as_object_mut)
        .ok_or_else(|| "session_meta payload is missing".to_string())?;
    payload.insert("model_provider".to_string(), Value::String(target.to_string()));
    let ending = if original.ends_with("\r\n") {
        "\r\n"
    } else if original.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    serde_json::to_string(&value).map(|s| format!("{s}{ending}")).map_err(|e| e.to_string())
}

fn atomic_replace_line(path: &Path, line_number: usize, replacement: &str, expected_len: u64,
                      expected_modified: SystemTime, preserve_modified: SystemTime,
                      preserve_accessed: SystemTime, mode: u32) -> Result<(), String> {
    let current = fs::metadata(path).map_err(|e| format!("{}: stat failed: {e}", path.display()))?;
    if current.len() != expected_len || current.modified().ok() != Some(expected_modified) {
        return Err(format!("{}: changed while processing; close Codex and retry", path.display()));
    }
    let file_name = path.file_name().ok_or_else(|| format!("{}: missing filename", path.display()))?;
    let temp = path.with_file_name(format!(".{}.sync-{}", file_name.to_string_lossy(), now_suffix()));
    let temp_guard = TempPath(temp.clone());
    let source = File::open(path).map_err(|e| format!("{}: open failed: {e}", path.display()))?;
    let mut target = OpenOptions::new().write(true).create_new(true).open(&temp)
        .map_err(|e| format!("{}: temp create failed: {e}", path.display()))?;
    let mut writer = BufWriter::new(&mut target);
    let mut reader = BufReader::new(source);
    let mut index = 0usize;
    let mut replaced = false;
    loop {
        let mut line = Vec::new();
        if reader.read_until(b'\n', &mut line).map_err(|e| format!("{}: copy failed: {e}", path.display()))? == 0 { break; }
        index += 1;
        if index == line_number {
            writer.write_all(replacement.as_bytes()).map_err(|e| e.to_string())?;
            replaced = true;
        }
        else { writer.write_all(&line).map_err(|e| e.to_string())?; }
    }
    if !replaced {
        return Err(format!("{}: session_meta line disappeared during rewrite", path.display()));
    }
    writer.flush().map_err(|e| e.to_string())?;
    drop(writer);
    target.sync_all().map_err(|e| format!("{}: fsync failed: {e}", path.display()))?;
    target.set_permissions(Permissions::from_mode(mode)).map_err(|e| e.to_string())?;
    target.set_times(FileTimes::new().set_accessed(preserve_accessed).set_modified(preserve_modified))
        .map_err(|e| e.to_string())?;
    let latest = fs::metadata(path).map_err(|e| e.to_string())?;
    if latest.len() != expected_len || latest.modified().ok() != Some(expected_modified) {
        return Err(format!("{}: changed during rewrite; close Codex and retry", path.display()));
    }
    fs::rename(&temp, path).map_err(|e| format!("{}: atomic replace failed: {e}", path.display()))?;
    std::mem::forget(temp_guard);
    Ok(())
}

fn process(entry: ManifestEntry, target: &str) -> Result<(ResultEntry, Option<ChangedFile>), String> {
    let meta = fs::metadata(&entry.path).map_err(|e| format!("{}: stat failed: {e}", entry.path.display()))?;
    let line = first_session_meta(&entry.path, &entry.id, &entry.source)?;
    let original_provider = line.2.clone();
    if original_provider == target {
        return Ok((ResultEntry {
            id: entry.id,
            path: entry.path,
            original_provider,
            changed: false,
            original_line_number: None,
            original_line: None,
        }, None));
    }
    let replacement = replacement_line(&line.1, target)?;
    let modified = meta.modified().map_err(|e| e.to_string())?;
    let accessed = meta.accessed().unwrap_or_else(|_| SystemTime::now());
    atomic_replace_line(&entry.path, line.0, &replacement, meta.len(), modified, modified,
                        accessed, meta.permissions().mode())?;
    let changed = ChangedFile {
        entry: ManifestEntry { id: entry.id.clone(), path: entry.path.clone(), source: entry.source.clone() },
        original_line_number: line.0, original_line: line.1, original_provider,
        original_len: meta.len(), original_modified: modified,
        original_accessed: accessed,
        original_mode: meta.permissions().mode(),
    };
    Ok((ResultEntry {
        id: entry.id,
        path: entry.path,
        original_provider: changed.original_provider.clone(),
        changed: true,
        original_line_number: Some(changed.original_line_number),
        original_line: Some(changed.original_line.clone()),
    }, Some(changed)))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let manifest = arg_value(&args, "--manifest").unwrap_or_else(|| usage());
    let target = arg_value(&args, "--target-provider").unwrap_or_else(|| usage());
    let workers: usize = arg_value(&args, "--workers").and_then(|v| v.parse().ok()).unwrap_or(4).clamp(1, 16);
    let file = File::open(&manifest).unwrap_or_else(|e| { eprintln!("manifest open failed: {e}"); std::process::exit(1); });
    let entries: Vec<ManifestEntry> = BufReader::new(file).lines().filter_map(|line| line.ok()).filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(&line).unwrap_or_else(|e| { eprintln!("manifest parse failed: {e}"); std::process::exit(1); })).collect();
    let total = entries.len();
    let queue = Arc::new(Mutex::new(VecDeque::from(entries)));
    let results = Arc::new(Mutex::new(Vec::new()));
    let changed = Arc::new(Mutex::new(Vec::new()));
    let first_error = Arc::new(Mutex::new(None::<String>));
    let done = Arc::new(Mutex::new(0usize));
    let mut handles = Vec::new();
    for _ in 0..workers {
        let queue = Arc::clone(&queue); let results = Arc::clone(&results); let changed = Arc::clone(&changed);
        let first_error = Arc::clone(&first_error); let done = Arc::clone(&done); let target = target.clone();
        handles.push(thread::spawn(move || loop {
            if first_error.lock().unwrap().is_some() { break; }
            let entry = queue.lock().unwrap().pop_front();
            let Some(entry) = entry else { break; };
            match process(entry, &target) {
                Ok((result, update)) => { results.lock().unwrap().push(result); if let Some(update) = update { changed.lock().unwrap().push(update); } }
                Err(error) => { *first_error.lock().unwrap() = Some(error); }
            }
            let mut count = done.lock().unwrap(); *count += 1;
            eprintln!("history sync: {count}/{total}");
        }));
    }
    for handle in handles { let _ = handle.join(); }
    let error = first_error.lock().unwrap().clone();
    if let Some(error) = error {
        for item in changed.lock().unwrap().iter().rev() {
            let current = fs::metadata(&item.entry.path);
            let current_len = current.as_ref().map(|m| m.len()).unwrap_or(item.original_len);
            let current_modified = current.and_then(|m| m.modified()).unwrap_or(item.original_modified);
            if let Err(rollback_error) = atomic_replace_line(
                &item.entry.path,
                item.original_line_number,
                &item.original_line,
                current_len,
                current_modified,
                item.original_modified,
                item.original_accessed,
                item.original_mode,
            ) { eprintln!("rollback failed: {rollback_error}"); }
        }
        println!("{}", serde_json::to_string(&Report { ok: false, results: vec![], error: Some(error) }).unwrap());
        std::process::exit(1);
    }
    let results = Arc::try_unwrap(results).unwrap().into_inner().unwrap();
    println!("{}", serde_json::to_string(&Report { ok: true, results, error: None }).unwrap());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_rollout(name: &str, id: &str, source: &str, provider: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("codex-history-sync-test-{}-{}", std::process::id(), now_suffix()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let first = serde_json::json!({
            "timestamp": "2026-01-01T00:00:00Z",
            "type": "session_meta",
            "payload": {"id": id, "source": source, "model_provider": provider}
        });
        fs::write(&path, format!("{}\n{{\"type\":\"event_msg\"}}\n", first)).unwrap();
        path
    }

    #[test]
    fn updates_only_session_provider() {
        let path = temp_rollout("rollout.jsonl", "thread-1", "cli", "provider-a");
        let entry = ManifestEntry { id: "thread-1".into(), path: path.clone(), source: "cli".into() };
        let (result, changed) = process(entry, "provider-b").unwrap();
        assert!(result.changed);
        assert!(changed.is_some());
        let content = fs::read_to_string(&path).unwrap();
        let first: Value = serde_json::from_str(content.lines().next().unwrap()).unwrap();
        assert_eq!(first["payload"]["model_provider"], "provider-b");
        assert!(content.contains("event_msg"));
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn rejects_thread_id_mismatch_without_writing() {
        let path = temp_rollout("rollout.jsonl", "thread-1", "cli", "provider-a");
        let before = fs::read(&path).unwrap();
        let entry = ManifestEntry { id: "thread-2".into(), path: path.clone(), source: "cli".into() };
        assert!(process(entry, "provider-b").is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}

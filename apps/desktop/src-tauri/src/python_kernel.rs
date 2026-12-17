use std::{collections::HashSet, fs, io::{BufRead, BufReader, Read, Write}, path::{Path, PathBuf}, process::{Child, ChildStdin, ChildStdout, Command, Stdio}, sync::{atomic::{AtomicBool, Ordering}, mpsc::{self, Receiver, RecvTimeoutError}, Arc, Mutex}, time::{Duration, Instant}};

use rusqlite::params;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::conversation::grants::ProjectSession;

use crate::{db, error, list_datasets_inner, now, storage_error, AppError, Result};

const BRIDGE: &str = include_str!("python_kernel.py");
const MAX_PYTHON_TRANSFER_BYTES: usize = 16 * 1024 * 1024;
const COMPLETION_REPLY_TIMEOUT: Duration = Duration::from_millis(350);
const COMPLETION_ID_PREFIX: &str = "completion:";
const MAX_COMPLETION_NAME_BYTES: usize = 255;
const MAX_COMPLETION_ITEMS: usize = 100;
const MAX_SUMMARY_ITEMS: usize = 64;
const MAX_SUMMARY_DIMENSIONS: usize = 16;
const MAX_SUMMARY_INTEGER: u64 = 9_007_199_254_740_991;
type BridgeOutput = Receiver<Result<BridgeReply>>;

#[derive(Clone, Serialize)]
pub(super) struct PythonEnvironment { path: String, version: String }
#[derive(Deserialize)]
struct BridgeReply {
    version: u32, id: String, status: String, count: Option<u64>, outputs: Option<Vec<PythonOutput>>,
    kind: Option<String>, name: Option<String>, publications: Option<Vec<PythonPublication>>,
    items: Option<serde_json::Value>,
    symbol: Option<serde_json::Value>,
    summary: Option<serde_json::Value>,
}
#[derive(Serialize, Deserialize)]
struct PythonPublication { name: String, columns: Vec<crate::analytics::ResultColumn>, rows: Vec<Vec<Option<String>>> }
#[derive(Serialize)]
struct PythonFile { id: String, name: String, path: String, source_fingerprint: String }
#[derive(Deserialize, Serialize)]
pub(super) struct PythonOutput {
    kind: String, text: String,
    #[serde(default)] mime: Option<String>,
    #[serde(default)] data: Option<String>,
    #[serde(default)] columns: Option<Vec<String>>,
    #[serde(default)] rows: Option<Vec<Vec<String>>>,
    #[serde(default)] truncated: bool,
}
#[derive(Serialize)]
pub(super) struct PythonResult { execution_id: String, status: String, count: Option<u64>, outputs: Vec<PythonOutput>, duration_ms: u128, python: String }
#[derive(Serialize)]
pub(super) struct PythonRuntime {
    status: &'static str, python: Option<String>, environment: Option<String>, generation: Option<String>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum CompletionMode { Names, Members, Columns }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum CompletionKind { Variable, Module, Method, Property, Column }

#[derive(Debug, Deserialize, Serialize)]
struct CompletionItem { name: String, kind: CompletionKind }

#[derive(Default, Serialize)]
pub(super) struct PythonCompletion { generation: Option<String>, items: Vec<CompletionItem> }

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum PythonParameterKind { PositionalOnly, PositionalOrKeyword, VarPositional, KeywordOnly, VarKeyword }

#[derive(Deserialize, Serialize)]
struct PythonParameter { name: String, kind: PythonParameterKind, optional: bool }

#[derive(Deserialize, Serialize)]
struct PythonSymbol { name: String, parameters: Option<Vec<PythonParameter>>, documentation: Option<String> }

#[derive(Default, Serialize)]
pub(super) struct PythonSymbolResult { generation: Option<String>, symbol: Option<PythonSymbol> }

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PythonVariable {
    name: String, type_name: String, scalar: Option<String>, length: Option<u64>, dimensions: Option<Vec<u64>>,
}

impl PythonVariable {
    fn is_valid(&self) -> bool {
        let text = |value: &str, limit| !value.is_empty() && value.len() <= limit && !value.chars().any(char::is_control);
        valid_identifier(&self.name) && !self.name.starts_with('_') && text(&self.type_name, MAX_COMPLETION_NAME_BYTES)
            && self.scalar.as_ref().is_none_or(|scalar| text(scalar, 384))
            && self.length.is_none_or(|length| length <= MAX_SUMMARY_INTEGER)
            && self.dimensions.as_ref().is_none_or(|shape| shape.len() <= MAX_SUMMARY_DIMENSIONS
                && shape.iter().all(|axis| *axis <= MAX_SUMMARY_INTEGER))
            && [self.scalar.is_some(), self.length.is_some(), self.dimensions.is_some()].into_iter()
                .filter(|has_value| *has_value).count() <= 1
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PythonVariableSummary { variables: Vec<PythonVariable>, truncated: bool }

#[derive(Default, Serialize)]
pub(super) struct PythonVariables {
    generation: Option<String>,
    #[serde(flatten)]
    summary: PythonVariableSummary,
}

struct Session {
    notebook: String, project: PathBuf, environment: PythonEnvironment,
    child: Mutex<Child>, input: Mutex<ChildStdin>, output: Mutex<BridgeOutput>,
    running: AtomicBool, interrupted: AtomicBool, generation: Mutex<Uuid>,
    completion_pending: Arc<AtomicBool>,
}
#[derive(Clone, Default)]
pub(super) struct PythonKernels(Arc<Mutex<Option<Arc<Session>>>>);

fn kernel_error(message: &str) -> AppError { error("python_kernel_error", message) }
fn working_dir(project: &Path) -> Result<PathBuf> {
    let conn = db(project)?;
    let mut statement = conn.prepare("SELECT path FROM datasets ORDER BY id").map_err(|_| storage_error())?;
    let paths = statement.query_map([], |row| row.get::<_, String>(0)).map_err(|_| storage_error())?;
    let mut parent: Option<PathBuf> = None;
    let mut names = HashSet::new();
    let mut shared = true;
    for path in paths {
        let path = PathBuf::from(path.map_err(|_| storage_error())?);
        let Some(folder) = path.parent() else { shared = false; break };
        let Some(name) = path.file_name() else { shared = false; break };
        if !names.insert(name.to_string_lossy().to_ascii_lowercase()) ||
            parent.as_ref().is_some_and(|old| !old.to_string_lossy().eq_ignore_ascii_case(&folder.to_string_lossy())) { shared = false; }
        if parent.is_none() { parent = Some(folder.to_path_buf()); }
    }
    if shared && parent.as_ref().is_some_and(|folder| folder.is_dir()) { return Ok(parent.unwrap()); }
    let scratch = project.join("notebook_files");
    fs::create_dir_all(&scratch).map_err(|_| storage_error())?;
    let resolved = fs::canonicalize(&scratch).map_err(|_| storage_error())?;
    if !resolved.starts_with(fs::canonicalize(project).map_err(|_| storage_error())?) {
        return Err(error("invalid_path", "The Notebook working folder points outside the project."));
    }
    Ok(resolved)
}
fn registered_file(project: &Path, name: &str) -> Result<PythonFile> {
    let conn = db(project)?;
    let datasets = list_datasets_inner(&conn)?;
    let dataset = crate::analytics::resolve_dataset(&datasets, name)?;
    if dataset.status != "ready" { return Err(error("dataset_unavailable", "The source file is missing or changed.")); }
    let path: String = conn.query_row("SELECT path FROM datasets WHERE id=?1",[&dataset.id],|row|row.get(0)).map_err(|_| storage_error())?;
    Ok(PythonFile { id: dataset.id.clone(), name: dataset.name.clone(), path, source_fingerprint: dataset.fingerprint.clone() })
}
fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)] {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command
}
fn command(path: &Path) -> Command {
    let mut command = hidden_command(path);
    // Keep the embedded bridge off the command line, which Windows limits to 32,767 characters.
    let bootstrap = format!("import sys; exec(compile(sys.stdin.buffer.read({}), '<dataforge-bridge>', 'exec'))", BRIDGE.len());
    command.args(["-u", "-c", &bootstrap]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    command
}
fn reply(reader: &mut BufReader<ChildStdout>) -> Result<BridgeReply> {
    let mut line = String::new();
    reader.take(48 * 1024 * 1024).read_line(&mut line).map_err(|_| kernel_error("Python kernel output could not be read."))?;
    let reply: BridgeReply = serde_json::from_str(&line).map_err(|_| kernel_error("Python kernel stopped or returned invalid output."))?;
    if reply.version != 3 { return Err(kernel_error("Unsupported Python kernel protocol.")); }
    Ok(reply)
}
fn completion_id(id: &str) -> bool { id.starts_with(COMPLETION_ID_PREFIX) }

fn bridge_output(mut reader: BufReader<ChildStdout>, pending: Arc<AtomicBool>) -> BridgeOutput {
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::spawn(move || loop {
        let result = reply(&mut reader);
        let failed = result.is_err();
        if result.as_ref().is_ok_and(|message| completion_id(&message.id)) {
            pending.store(false, Ordering::Release);
        }
        if sender.send(result).is_err() || failed { break; }
    });
    receiver
}

fn response(output: &BridgeOutput, id: &str, deadline: Option<Instant>) -> Result<Option<BridgeReply>> {
    loop {
        let message = match deadline {
            Some(until) => match output.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(message) => message?,
                Err(RecvTimeoutError::Timeout) => return Ok(None),
                Err(RecvTimeoutError::Disconnected) => return Err(kernel_error("Python kernel stopped.")),
            },
            None => output.recv().map_err(|_| kernel_error("Python kernel stopped."))??,
        };
        if message.id == id { return Ok(Some(message)); }
        if !completion_id(&message.id) { return Err(kernel_error("Python kernel response did not match the request.")); }
        if deadline.is_some_and(|until| Instant::now() >= until) { return Ok(None); }
    }
}

fn valid_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= MAX_COMPLETION_NAME_BYTES
        && chars.next().is_some_and(|ch| ch == '_' || unicode_ident::is_xid_start(ch))
        && chars.all(unicode_ident::is_xid_continue)
}

fn valid_column(name: &str) -> bool {
    name.len() <= MAX_COMPLETION_NAME_BYTES && !name.chars().any(char::is_control)
}

fn send(session: &Session, value: serde_json::Value) -> Result<()> {
    let mut input = session.input.lock().map_err(|_| kernel_error("Python kernel is unavailable."))?;
    writeln!(input, "{value}").map_err(|_| kernel_error("Python kernel stopped."))?;
    input.flush().map_err(|_| kernel_error("Python kernel stopped."))
}
fn check_environment(path: &Path) -> Result<PythonEnvironment> {
    if !path.is_absolute() || !path.is_file() || !path.file_name().is_some_and(|name| name.to_string_lossy().to_ascii_lowercase().starts_with("python")) {
        return Err(error("invalid_python", "Choose an existing Python executable."));
    }
    let mut child = hidden_command(path).args(["-c", "import ipykernel,jupyter_client,sys; print(sys.version.split()[0])"])
        .stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_| error("invalid_python", "Python could not start."))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().map_err(|_| kernel_error("Python environment check failed."))?.is_none() {
        if Instant::now() >= deadline { let _ = child.kill(); let _ = child.wait(); return Err(kernel_error("Python environment check timed out.")); }
        std::thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output().map_err(|_| kernel_error("Python environment check failed."))?;
    if !output.status.success() { return Err(error("python_missing_kernel", "This Python environment needs ipykernel and jupyter_client installed.")); }
    let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if version.len() > 40 || version.is_empty() { return Err(kernel_error("Python version could not be read.")); }
    Ok(PythonEnvironment { path: path.to_string_lossy().into_owned(), version })
}
pub(super) fn discover() -> Vec<PythonEnvironment> {
    let mut candidates = Vec::<PathBuf>::new();
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) { candidates.push(dir.join("python.exe")); candidates.push(dir.join("python3.exe")); }
    }
    #[cfg(windows)]
    if let Ok(output) = hidden_command("py").arg("-0p").output() {
        if output.status.success() {
            candidates.extend(launcher_paths(&String::from_utf8_lossy(&output.stdout)));
        }
    }
    if let Ok(output) = hidden_command("uv").args(["--no-cache", "python", "list", "--only-installed"]).output() {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            if let Some((_,path)) = line.split_once("     ") { candidates.push(PathBuf::from(path.trim())); }
        }
    }
    let mut seen = std::collections::HashSet::new();
    candidates.into_iter().filter(|path| seen.insert(path.to_string_lossy().to_ascii_lowercase()))
        .filter_map(|path| check_environment(&path).ok()).collect()
}
#[cfg(windows)]
fn launcher_paths(output: &str) -> Vec<PathBuf> {
    output.lines().filter_map(|line| {
        let start = line.find(":\\")?;
        let letter = line[..start].chars().last().filter(|ch| ch.is_ascii_alphabetic())?;
        Some(PathBuf::from(format!("{}{}", letter, line[start..].trim())))
    }).collect()
}
pub(super) fn inspect(path: &str) -> Result<PythonEnvironment> { check_environment(Path::new(path)) }

impl PythonKernels {
    pub(super) fn status(&self, notebook: &str) -> PythonRuntime {
        let Ok(slot)=self.0.try_lock() else { return PythonRuntime { status:"unavailable",python:None,environment:None,generation:None } };
        let Some(session)=slot.as_ref().filter(|session|session.notebook==notebook) else { return PythonRuntime { status:"stopped",python:None,environment:None,generation:None } };
        let alive = session.is_alive();
        PythonRuntime { status:if !alive {"stopped"} else if session.running.load(Ordering::Acquire) {"running"} else {"idle"},
            python:Some(session.environment.version.clone()), environment:Some(session.environment.path.clone()),
            generation: alive.then(|| session.generation()).flatten().map(|value| value.to_string()) }
    }
    pub(super) fn is_running(&self) -> bool {
        self.0.lock().ok().and_then(|slot| slot.as_ref().map(|s|s.running.load(Ordering::Acquire))).unwrap_or(false)
    }
    fn session(&self, project: &Path, notebook: &str, python: &str) -> Result<Arc<Session>> {
        let mut slot = self.0.lock().map_err(|_| kernel_error("Python kernel state is unavailable."))?;
        if let Some(current) = slot.as_ref() {
            if current.project == project && current.notebook == notebook && current.environment.path == python { return Ok(current.clone()); }
            if current.running.load(Ordering::Acquire) { return Err(kernel_error("Wait for the running Python cell before switching kernels.")); }
        }
        if let Some(old) = slot.take() { old.close(); }
        let environment = inspect(python)?;
        let mut child = command(Path::new(python)).spawn().map_err(|_| kernel_error("Python kernel could not start."))?;
        let mut input = child.stdin.take().ok_or_else(|| kernel_error("Python kernel input is unavailable."))?;
        let output = child.stdout.take().ok_or_else(|| kernel_error("Python kernel output is unavailable."))?;
        if input.write_all(BRIDGE.as_bytes()).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(kernel_error("Python kernel bridge could not be loaded."));
        }
        let mut reader = BufReader::new(output);
        let ready = reply(&mut reader)?;
        if ready.status != "ready" { return Err(kernel_error("Python kernel did not become ready.")); }
        let completion_pending = Arc::new(AtomicBool::new(false));
        let output = bridge_output(reader, completion_pending.clone());
        let session = Arc::new(Session { notebook: notebook.into(), project: project.into(), environment,
            child: Mutex::new(child), input: Mutex::new(input), output: Mutex::new(output),
            running: AtomicBool::new(false), interrupted: AtomicBool::new(false),
            generation: Mutex::new(Uuid::new_v4()), completion_pending });
        *slot = Some(session.clone());
        Ok(session)
    }
    pub(super) fn interrupt(&self, notebook: &str) -> Result<()> {
        let slot = self.0.lock().map_err(|_| kernel_error("Python kernel state is unavailable."))?;
        let session = slot.as_ref().filter(|s| s.notebook == notebook).ok_or_else(|| kernel_error("No Python kernel is active for this notebook."))?;
        session.interrupted.store(true, Ordering::Release);
        send(session, serde_json::json!({"version":3,"id":"interrupt","action":"interrupt"}))
    }
    pub(super) fn restart(&self, notebook: &str) -> Result<()> {
        let slot = self.0.lock().map_err(|_| kernel_error("Python kernel state is unavailable."))?;
        let session = slot.as_ref().filter(|s| s.notebook == notebook).ok_or_else(|| kernel_error("No Python kernel is active for this notebook."))?;
        if session.running.load(Ordering::Acquire) { return Err(kernel_error("Interrupt the running cell before restarting.")); }
        session.advance_generation()?;
        let output = session.output.lock().map_err(|_| kernel_error("Python kernel is unavailable."))?;
        send(session, serde_json::json!({"version":3,"id":"restart","action":"restart"}))?;
        if !response(&output, "restart", None)?.is_some_and(|reply| reply.status == "restarted") {
            return Err(kernel_error("Python kernel restart failed."));
        }
        Ok(())
    }
    pub(super) fn complete(
        &self, project: &ProjectSession, notebook: &str, python: &str, generation: Uuid,
        mode: CompletionMode, target: Option<&str>, prefix: &str,
    ) -> PythonCompletion {
        self.complete_current(project, notebook, python, generation, mode, target, prefix).unwrap_or_default()
    }

    fn complete_current(
        &self, project: &ProjectSession, notebook: &str, python: &str, generation: Uuid,
        mode: CompletionMode, target: Option<&str>, prefix: &str,
    ) -> Option<PythonCompletion> {
        let target_valid = match mode {
            CompletionMode::Names => target.is_none(),
            CompletionMode::Members | CompletionMode::Columns => target.is_some_and(valid_identifier),
        };
        let prefix_valid = match mode {
            CompletionMode::Columns => valid_column(prefix),
            _ => prefix.is_empty() || valid_identifier(prefix),
        };
        if !target_valid || !prefix_valid { return None; }
        let reply = self.request_metadata(project, notebook, python, generation, serde_json::json!({
            "mode":mode, "target":target, "prefix":prefix,
        }))?;
        let mut items: Vec<CompletionItem> = serde_json::from_value(reply.items?).ok()?;
        if items.len() > MAX_COMPLETION_ITEMS { return None; }
        items.retain(|item| match item.kind {
            CompletionKind::Column => !item.name.is_empty() && valid_column(&item.name),
            _ => valid_identifier(&item.name),
        });
        Some(PythonCompletion { generation: Some(generation.to_string()), items })
    }

    pub(super) fn symbol(
        &self, project: &ProjectSession, notebook: &str, python: &str, generation: Uuid,
        target: Option<&str>, name: &str,
    ) -> PythonSymbolResult {
        if !valid_identifier(name) || target.is_some_and(|value| !valid_identifier(value)) {
            return PythonSymbolResult::default();
        }
        let Some(reply) = self.request_metadata(project, notebook, python, generation, serde_json::json!({
            "mode":"symbol", "target":target, "name":name,
        })) else { return PythonSymbolResult::default(); };
        let symbol = reply.symbol.and_then(|raw| serde_json::from_value::<PythonSymbol>(raw).ok())
            .filter(|symbol| symbol.name == name
                && symbol.parameters.as_ref().is_none_or(|args| args.len() <= 32
                    && args.iter().all(|arg| valid_identifier(&arg.name)))
                && symbol.documentation.as_ref().is_none_or(|doc| doc.len() <= 2048
                    && !doc.chars().any(char::is_control)));
        PythonSymbolResult { generation: Some(generation.to_string()), symbol }
    }

    pub(super) fn variables(
        &self, project: &ProjectSession, notebook: &str, python: &str, generation: Uuid,
    ) -> PythonVariables {
        let Some(summary) = self.request_metadata(project, notebook, python, generation, serde_json::json!({
            "mode": "variables",
        })).and_then(|reply| reply.summary).and_then(|raw| serde_json::from_value::<PythonVariableSummary>(raw).ok())
        else { return PythonVariables::default(); };
        let mut names = HashSet::new();
        if summary.variables.len() > MAX_SUMMARY_ITEMS ||
            !summary.variables.iter().all(|variable| variable.is_valid() && names.insert(&variable.name)) {
            return PythonVariables::default();
        }
        PythonVariables { generation: Some(generation.to_string()), summary }
    }

    fn request_metadata(
        &self, project: &ProjectSession, notebook: &str, python: &str, generation: Uuid,
        mut request: serde_json::Value,
    ) -> Option<BridgeReply> {
        if notebook.len() > 128 || python.len() > 32_768 { return None; }
        drop(project.guard().ok()?);
        let slot = self.0.try_lock().ok()?;
        let session = slot.as_ref().filter(|session|
            session.project == project.path() && session.notebook == notebook && session.environment.path == python
        )?.clone();
        drop(slot);

        let output = session.output.try_lock().ok()?;
        if session.running.load(Ordering::Acquire) || session.generation()? != generation || !session.is_alive() {
            return None;
        }
        // The reader clears this when the outstanding terminal frame arrives.
        // A timed-out request cannot queue additional kernel inspections.
        if session.completion_pending.swap(true, Ordering::AcqRel) { return None; }
        let id = format!("{COMPLETION_ID_PREFIX}{}", Uuid::new_v4());
        let deadline = Instant::now() + COMPLETION_REPLY_TIMEOUT;
        request["version"] = serde_json::json!(3);
        request["action"] = serde_json::json!("complete_v1");
        request["id"] = serde_json::json!(id);
        if send(&session, request).is_err() {
            session.completion_pending.store(false, Ordering::Release);
            return None;
        }
        let reply = response(&output, &id, Some(deadline)).ok()??;
        drop(output);
        if reply.status != "completed" { return None; }
        // Release the wire before checking ownership so restart and close can take precedence.
        drop(project.guard().ok()?);
        let slot = self.0.try_lock().ok()?;
        if !slot.as_ref().is_some_and(|current| Arc::ptr_eq(current, &session)) || !session.is_alive()
            || session.running.load(Ordering::Acquire) || session.generation()? != generation {
            return None;
        }
        Some(reply)
    }

    pub(super) fn close(&self) {
        if let Ok(mut slot) = self.0.lock() { if let Some(session) = slot.take() { session.close(); } }
    }
}
impl Session {
    fn is_alive(&self) -> bool {
        self.child.try_lock().ok().and_then(|mut child| child.try_wait().ok()).is_some_and(|status| status.is_none())
    }
    fn generation(&self) -> Option<Uuid> { self.generation.lock().ok().map(|generation| *generation) }
    fn advance_generation(&self) -> Result<()> {
        *self.generation.lock().map_err(|_| kernel_error("Python kernel is unavailable."))? = Uuid::new_v4();
        Ok(())
    }
    fn close(&self) {
        let _ = send(self, serde_json::json!({"version":3,"id":"shutdown","action":"shutdown"}));
        if let Ok(mut child) = self.child.lock() {
            let until = Instant::now() + Duration::from_secs(2);
            while Instant::now() < until { if child.try_wait().ok().flatten().is_some() { return; } std::thread::sleep(Duration::from_millis(20)); }
            let _ = child.kill(); let _ = child.wait();
        }
    }
}
impl Drop for PythonKernels { fn drop(&mut self) { if Arc::strong_count(&self.0) == 1 { self.close(); } } }

pub(super) fn execute(kernels: &PythonKernels, project: &Path, notebook: &str, block: &str, code: &str, python: &str, id: &str,
    dataset_id: Option<&str>, sql_execution_id: Option<&str>, analytics: &crate::analytics::AnalyticsControl) -> Result<PythonResult> {
    if code.len() > 20_000 { return Err(error("invalid_python", "Python Code cells are limited to 20 KB.")); }
    let metadata = db(project)?;
    let (saved, language): (String,String) = metadata.query_row(
        "SELECT content,language FROM notebook_blocks WHERE id=?1 AND notebook_id=?2 AND kind='code'",[block,notebook],|r|Ok((r.get(0)?,r.get(1)?)))
        .map_err(|_| error("invalid_block", "Choose a saved Python Code cell."))?;
    if saved != code || language != "python" { return Err(error("invalid_block", "Save the Python Code cell before running it.")); }
    let mut inputs = Vec::new();
    if let Some(dataset_id) = dataset_id.filter(|id| !id.is_empty()) {
        inputs.push(crate::analytics::dataset_for_python(project,dataset_id,analytics)?);
    }
    if let Some(sql_id) = sql_execution_id.filter(|id| !id.is_empty()) {
        inputs.push(crate::code_outputs::sql_for_python(project,sql_id)?);
    }
    if serde_json::to_vec(&inputs).map_err(|_| kernel_error("Python input could not be serialized."))?.len()>MAX_PYTHON_TRANSFER_BYTES {
        return Err(error("input_limit","Selected Python inputs exceed the 16 MiB combined transfer budget."));
    }
    let workdir = working_dir(project)?;
    let session = kernels.session(project,notebook,python)?;
    if session.running.swap(true,Ordering::AcqRel) { return Err(kernel_error("Another Python cell is running.")); }
    struct RunningFlag<'a>(&'a AtomicBool);
    impl Drop for RunningFlag<'_> { fn drop(&mut self) { self.0.store(false,Ordering::Release); } }
    let _running = RunningFlag(&session.running);
    session.advance_generation()?;
    session.interrupted.store(false,Ordering::Release);
    let started = now(); let clock = Instant::now();
    let project_id: String = metadata.query_row("SELECT id FROM project LIMIT 1",[],|r|r.get(0)).map_err(|_| kernel_error("Project metadata is unavailable."))?;
    let mut file_inputs: Vec<PythonFile> = Vec::new();
    let provenance: Vec<_> = inputs.iter().map(|item|serde_json::json!({"kind":item.kind,"id":item.id,"name":item.name,
        "source_fingerprint":item.source_fingerprint,"representation_id":item.representation_id,
        "duckdb_version":item.duckdb_version,"has_more":item.has_more})).collect();
    let mut parameters = serde_json::json!({"version":3,"notebook_id":notebook,"code_block_id":block,"code":code,"python":session.environment.version,"inputs":provenance,"analytical_limit_bytes":crate::named_results::MAX_TABLE_BYTES}).to_string();
    metadata.execute("INSERT INTO executions (id,project_id,dataset_id,source_fingerprint,operation_type,parameters,started_at,status,schema_version) VALUES (?1,?2,'','','python',?3,?4,'running',3)",params![id,project_id,parameters,started])
        .map_err(|_| kernel_error("Python execution could not be recorded."))?;
    let work = (|| {
        let output = session.output.lock().map_err(|_| kernel_error("Python kernel is unavailable."))?;
        send(&session,serde_json::json!({"version":3,"id":id,"action":"execute","code":code,"inputs":&inputs,"workdir":workdir.to_string_lossy()}))?;
        let mut requests=0usize;
        let response = loop {
            let response = response(&output, id, None)?.ok_or_else(|| kernel_error("Python kernel stopped."))?;
            if response.status != "input_request" { break response; }
            requests+=1;
            let kind=response.kind.as_deref().unwrap_or_default();
            let name=response.name.as_deref().unwrap_or_default();
            if requests>16 || inputs.len()+file_inputs.len()>=16 || name.is_empty() || name.len()>255 || !matches!(kind,"dataset"|"named_result"|"file") {
                send(&session,serde_json::json!({"version":3,"id":id,"action":"inputs","error":"Python requested too many or invalid inputs."}))?;
                continue;
            }
            if kind=="file" {
                let answer = match registered_file(project,name) {
                    Ok(file) => {
                        let answer=serde_json::json!({"version":3,"id":id,"action":"inputs","file":&file});
                        file_inputs.push(file);
                        answer
                    },
                    Err(failure) => serde_json::json!({"version":3,"id":id,"action":"inputs","error":failure.message}),
                };
                send(&session,answer)?;
                continue;
            }
            let resolved=if inputs.len()>=16 {
                Err(kernel_error("Python requested too many or invalid analytical inputs."))
            } else if kind=="dataset" { crate::analytics::dataset_for_python(project,name,analytics) }
                else { crate::named_results::for_python(project,name) };
            let answer = match resolved {
                Ok(table) if serde_json::to_vec(&inputs.iter().chain(std::iter::once(&table)).collect::<Vec<_>>()).map_err(|_| kernel_error("Python inputs could not be serialized."))?.len() <= MAX_PYTHON_TRANSFER_BYTES => {
                    let response = serde_json::json!({"version":3,"id":id,"action":"inputs","input":&table});
                    inputs.push(table);
                    response
                },
                Ok(_) => serde_json::json!({"version":3,"id":id,"action":"inputs","error":"Analytical inputs exceed the 16 MiB combined Python transfer budget."}),
                Err(failure) => serde_json::json!({"version":3,"id":id,"action":"inputs","error":failure.message}),
            };
            send(&session,answer)?;
        };
        let mut provenance: Vec<_> = inputs.iter().map(|item|serde_json::json!({"kind":item.kind,"id":item.id,"name":item.name,
            "source_fingerprint":item.source_fingerprint,"representation_id":item.representation_id,
            "duckdb_version":item.duckdb_version,"has_more":item.has_more})).collect();
        provenance.extend(file_inputs.iter().map(|item|serde_json::json!({"kind":"file_reference","id":item.id,"name":item.name,"source_fingerprint":item.source_fingerprint})));
        parameters = serde_json::json!({"version":3,"notebook_id":notebook,"code_block_id":block,"code":code,"python":session.environment.version,"inputs":provenance,"analytical_limit_bytes":crate::named_results::MAX_TABLE_BYTES}).to_string();
        metadata.execute("UPDATE executions SET parameters=?1 WHERE id=?2",params![parameters,id]).map_err(|_| kernel_error("Python input provenance could not be recorded."))?;
        let outputs = response.outputs.unwrap_or_default();
        let mut bytes = 0usize;
        if outputs.len() > 200 || outputs.iter().any(|o| {
            bytes += o.text.len();
            match o.kind.as_str() {
                "stdout"|"stderr"|"result"|"error" => false,
                "image" => {
                    let Some(data) = o.data.as_ref() else { return true };
                    bytes += data.len() * 3 / 4;
                    !matches!(o.mime.as_deref(),Some("image/png"|"image/jpeg")) || data.len() > 1024*1024 ||
                        !data.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'+'|b'/'|b'='))
                },
                "table" => {
                    let (Some(columns),Some(rows)) = (&o.columns,&o.rows) else { return true };
                    bytes += columns.iter().map(String::len).sum::<usize>();
                    bytes += rows.iter().flatten().map(String::len).sum::<usize>();
                    columns.is_empty() || columns.len()>64 || rows.len()>200 ||
                        rows.iter().any(|row|row.len()>64) ||
                        columns.iter().chain(rows.iter().flatten()).any(|cell|cell.len()>4096)
                },
                _ => true,
            }
        }) || bytes > 1024*1024 { return Err(kernel_error("Python output exceeded the limit or had an unsupported format.")); }
        let status = if session.interrupted.load(Ordering::Acquire) { "interrupted" } else { response.status.as_str() };
        if !matches!(status,"succeeded"|"failed"|"interrupted") { return Err(kernel_error("Invalid Python execution status.")); }
        let publications=response.publications.unwrap_or_default();
        if publications.len()>4 || serde_json::to_vec(&publications).map_err(|_|kernel_error("Python publications could not be serialized."))?.len()>MAX_PYTHON_TRANSFER_BYTES ||
            publications.iter().any(|item|crate::named_results::validate_table(&crate::named_results::Table{columns:item.columns.clone(),rows:item.rows.clone()}).is_err()) {
            return Err(error("result_limit","Python published an invalid or oversized table."));
        }
        let candidates=publications.iter().map(|item|(item.name.clone(),crate::named_results::Table{columns:item.columns.clone(),rows:item.rows.clone()},None)).collect::<Vec<_>>();
        if status=="succeeded" { crate::named_results::validate_publications(&metadata,&candidates)?; }
        Ok((status.to_string(),response.count,outputs,publications))
    })();
    let (status,count,outputs,publications) = work.unwrap_or_else(|failure| ("failed".into(),None,vec![PythonOutput {kind:"error".into(),text:failure.message,mime:None,data:None,columns:None,rows:None,truncated:false}],Vec::new()));
    let duration_ms = clock.elapsed().as_millis();
    let result = PythonResult { execution_id:id.into(),status:status.clone(),count,outputs,duration_ms,python:session.environment.version.clone() };
    if let Err(failure) = crate::code_outputs::store(&metadata,block,id,"python",&result) {
        let _ = metadata.execute("UPDATE executions SET completed_at=?1,status='failed',error_summary=?2 WHERE id=?3",params![now(),failure.message,id]);
        return Err(failure);
    }
    metadata.execute("UPDATE executions SET completed_at=?1,status=?2,error_summary=?3 WHERE id=?4",
        params![now(),status,result.outputs.iter().find(|o|o.kind=="error").map(|o|o.text.chars().take(500).collect::<String>()),id])
        .map_err(|_| kernel_error("Python execution status could not be recorded."))?;
    if status=="succeeded" && !publications.is_empty() {
        let items=publications.into_iter().map(|item|(item.name,crate::named_results::Table{columns:item.columns,rows:item.rows},None)).collect::<Vec<_>>();
        if let Err(failure)=crate::named_results::publish_many(&metadata,id,&items) {
            metadata.execute("UPDATE executions SET status='failed',error_summary=?1 WHERE id=?2",params![failure.message,id]).map_err(|_|storage_error())?;
            return Err(failure);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registered_filenames_and_file_references_reach_real_kernel() {
        let Ok(python)=std::env::var("DATAFORGE_TEST_PYTHON") else { return };
        let root=std::env::temp_dir().join(format!("dataforge-files-test-{}",uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let project=crate::create_project_inner("Files",root.to_str().unwrap()).unwrap();
        let path=Path::new(&project.project.path);
        let sales=root.join("BigMart_Sales.csv"); let lookup=root.join("Lookup.csv");
        fs::write(&sales,"ID,Amount\n1,10\n2,20\n").unwrap();
        fs::write(&lookup,"ID,Weight\n1,2\n2,3\n").unwrap();
        crate::register_csv_inner(path,sales.to_str().unwrap()).unwrap();
        crate::register_csv_inner(path,lookup.to_str().unwrap()).unwrap();
        assert_eq!(working_dir(path).unwrap(),root.canonicalize().unwrap());
        let note=serde_json::to_value(crate::notebook::create_notebook_inner(path,"Files").unwrap()).unwrap();
        let note_id=note["id"].as_str().unwrap();
        let code="import pandas as pd\na=pd.read_csv('BigMart_Sales.csv'); b=pd.read_csv('Lookup.csv'); joined=a.merge(b,on='ID'); print(int((joined['Amount']*joined['Weight']).sum()))";
        let block=serde_json::to_value(crate::notebook::add_block_inner(path,note_id,"code",code,None,None,None,Some("python")).unwrap()).unwrap();
        let block_id=block["id"].as_str().unwrap();
        let kernels=PythonKernels::default(); let control=crate::analytics::AnalyticsControl::default();
        let run=|source: &str| execute(&kernels,path,note_id,block_id,source,&python,&uuid::Uuid::new_v4().to_string(),None,None,&control).unwrap();
        let first=run(code);
        assert_eq!(first.status,"succeeded","{:?}",first.outputs.iter().map(|o|&o.text).collect::<Vec<_>>());
        assert!(first.outputs.iter().any(|o|o.text.contains("80")));
        fs::create_dir(root.join("custom")).unwrap();
        let change_dir="import os; os.chdir('custom')";
        crate::notebook::update_block_inner(path,block_id,change_dir,Some("python")).unwrap();
        assert_eq!(run(change_dir).status,"succeeded");
        let current_dir="import os; print(os.path.basename(os.getcwd()))";
        crate::notebook::update_block_inner(path,block_id,current_dir,Some("python")).unwrap();
        let after_chdir=run(current_dir);
        assert!(after_chdir.outputs.iter().any(|o|o.text.contains("custom")),"{:?}",after_chdir.outputs.iter().map(|o|&o.text).collect::<Vec<_>>());
        kernels.restart(note_id).unwrap();
        crate::notebook::update_block_inner(path,block_id,code,Some("python")).unwrap();
        let after_restart=run(code);
        assert_eq!(after_restart.status,"succeeded");
        let other=root.join("other"); fs::create_dir(&other).unwrap();
        let duplicate=other.join("BigMart_Sales.csv"); fs::write(&duplicate,"ID,Amount\n1,100\n").unwrap();
        let second=crate::register_csv_inner(path,duplicate.to_str().unwrap()).unwrap();
        assert_eq!(working_dir(path).unwrap(),path.join("notebook_files").canonicalize().unwrap());
        let ref_code=format!("import pandas as pd\ntry:\n pd.read_csv('BigMart_Sales.csv')\nexcept FileNotFoundError:\n print('plain missing')\ntry:\n dataforge.file('BigMart_Sales.csv')\nexcept ValueError as error:\n print('ambiguous', error)\na=pd.read_csv(dataforge.file('dataset_{}')); b=pd.read_csv(dataforge.file('Lookup.csv')); dataforge.publish('from_file',a); print(int(a.Amount.iloc[0]), int(b.Weight.iloc[0]))",second.id.replace('-',""));
        crate::notebook::update_block_inner(path,block_id,&ref_code,Some("python")).unwrap();
        let referenced=run(&ref_code);
        assert_eq!(referenced.status,"succeeded","{:?}",referenced.outputs.iter().map(|o|&o.text).collect::<Vec<_>>());
        let text=referenced.outputs.iter().map(|o|o.text.as_str()).collect::<String>();
        assert!(text.contains("plain missing") && text.contains("ambiguous") && text.contains("100 2"),"{text}");
        let handle=format!("dataset_{}",second.id.replace('-',""));
        assert!(text.contains(handle.as_str()));
        let params:String=db(path).unwrap().query_row("SELECT parameters FROM executions WHERE id=?1",[referenced.execution_id],|row|row.get(0)).unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(&params).unwrap()["inputs"].as_array().unwrap().iter().filter(|input|input["kind"]=="file_reference").count(),2);
        assert!(!params.contains(other.to_string_lossy().as_ref()));
        fs::remove_file(&duplicate).unwrap();
        assert!(crate::named_results::list(path).unwrap().iter().any(|item|item.name.as_deref()==Some("from_file") && item.stale));
        let missing_code=format!("dataforge.file('dataset_{}')",second.id.replace('-',""));
        crate::notebook::update_block_inner(path,block_id,&missing_code,Some("python")).unwrap();
        let missing=run(&missing_code);
        assert_eq!(missing.status,"failed");
        assert!(missing.outputs.iter().any(|o|o.text.contains("missing or changed")));
        let switch_root=root.join("switch"); fs::create_dir(&switch_root).unwrap();
        let switched=crate::create_project_inner("Switched",switch_root.to_str().unwrap()).unwrap();
        let switched_path=Path::new(&switched.project.path);
        let switched_csv=switch_root.join("BigMart_Sales.csv"); fs::write(&switched_csv,"ID,Amount\n1,777\n").unwrap();
        crate::register_csv_inner(switched_path,switched_csv.to_str().unwrap()).unwrap();
        let switched_note=serde_json::to_value(crate::notebook::create_notebook_inner(switched_path,"Files").unwrap()).unwrap();
        let switched_id=switched_note["id"].as_str().unwrap();
        let switched_code="import pandas as pd; print(int(pd.read_csv('BigMart_Sales.csv').Amount.iloc[0]))";
        let switched_block=serde_json::to_value(crate::notebook::add_block_inner(switched_path,switched_id,"code",switched_code,None,None,None,Some("python")).unwrap()).unwrap();
        let switched_result=execute(&kernels,switched_path,switched_id,switched_block["id"].as_str().unwrap(),switched_code,&python,&uuid::Uuid::new_v4().to_string(),None,None,&control).unwrap();
        assert_eq!(switched_result.status,"succeeded");
        assert!(switched_result.outputs.iter().any(|o|o.text.contains("777")));
        kernels.close(); fs::remove_dir_all(root).unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn parses_windows_launcher_interpreters() {
        assert_eq!(launcher_paths(" -V:3.13 * C:\\Python313\\python.exe\n -V:3.12 C:\\Users\\Me\\Python312\\python.exe\n"),
            vec![PathBuf::from("C:\\Python313\\python.exe"), PathBuf::from("C:\\Users\\Me\\Python312\\python.exe")]);
    }
    #[test]
    fn named_results_cross_sql_python_and_cleanup() {
        let Ok(python)=std::env::var("DATAFORGE_TEST_PYTHON") else { return };
        let root=std::env::temp_dir().join(format!("dataforge-results-test-{}",uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let project=crate::create_project_inner("Results",root.to_str().unwrap()).unwrap();
        let path=Path::new(&project.project.path);
        let csv=root.join("people.csv"); std::fs::write(&csv,"ID,Amount\n1,10\n2,20\n").unwrap();
        crate::register_csv_inner(path,csv.to_str().unwrap()).unwrap();
        let note=serde_json::to_value(crate::notebook::create_notebook_inner(path,"Results").unwrap()).unwrap();
        let note_id=note["id"].as_str().unwrap();
        let sql="SELECT ID, Amount FROM \"people.csv\" ORDER BY ID";
        let sql_block=serde_json::to_value(crate::notebook::add_block_inner(path,note_id,"code",sql,None,None,None,Some("sql")).unwrap()).unwrap();
        let sql_block_id=sql_block["id"].as_str().unwrap();
        let control=crate::analytics::AnalyticsControl::default();
        let first=crate::analytics::run_notebook_sql_named_inner(path,"",sql_block_id,sql,Some("base_values"),&control,uuid::Uuid::new_v4().to_string()).unwrap();
        assert!(!first.has_more);
        let first_result=crate::named_results::list(path).unwrap().into_iter().find(|r|r.name.as_deref()==Some("base_values")).unwrap();
        let explored=crate::named_results::explore(path).unwrap();
        assert_eq!(explored.iter().find(|item|item.result.id==first_result.id).unwrap().row_count,Some(2));
        assert_eq!(explored.iter().find(|item|item.result.id==first_result.id).unwrap().columns[1].data_type,"integer");
        let stable=format!("result_{}",first_result.id.replace('-',""));
        let code="result_name='base_values'; a=dataforge.result(result_name); dataforge.publish('doubled', a.assign(Double=a['Amount']*2)); print(a['Amount'].dtype, a.attrs['dataforge']['extent'])";
        let py_block=serde_json::to_value(crate::notebook::add_block_inner(path,note_id,"code",code,None,None,None,Some("python")).unwrap()).unwrap();
        let py_block_id=py_block["id"].as_str().unwrap();
        let kernels=PythonKernels::default();
        let py=execute(&kernels,path,note_id,py_block_id,code,&python,&uuid::Uuid::new_v4().to_string(),None,None,&control).unwrap();
        assert_eq!(py.status,"succeeded","{:?}",py.outputs.iter().map(|o|o.text.as_str()).collect::<Vec<_>>());
        assert!(py.outputs.iter().any(|o|o.text.contains("Int64 complete")));
        let join="SELECT b.ID, d.Double FROM base_values b JOIN doubled d ON b.ID=d.ID ORDER BY b.ID";
        crate::notebook::update_block_inner(path,sql_block_id,join,Some("sql")).unwrap();
        let joined=crate::analytics::run_notebook_sql_named_inner(path,"",sql_block_id,join,Some("joined_values"),&control,uuid::Uuid::new_v4().to_string()).unwrap();
        assert_eq!(joined.rows,vec![vec![Some("1".into()),Some("20".into())],vec![Some("2".into()),Some("40".into())]]);
        assert_eq!(serde_json::to_value(&joined).unwrap()["columns"][1]["data_type"],"integer");
        let joined_id=serde_json::to_value(&joined).unwrap()["execution"]["id"].as_str().unwrap().to_string();
        let joined_parameters:String=db(path).unwrap().query_row("SELECT parameters FROM executions WHERE id=?1",[&joined_id],|r|r.get(0)).unwrap();
        let provenance:serde_json::Value=serde_json::from_str(&joined_parameters).unwrap();
        assert_eq!(provenance["result_inputs"].as_array().unwrap().len(),2);
        let by_id=format!("SELECT count(*) FROM \"{stable}\"");
        crate::notebook::update_block_inner(path,sql_block_id,&by_id,Some("sql")).unwrap();
        assert_eq!(crate::analytics::run_notebook_sql_inner(path,"",sql_block_id,&by_id,&control,uuid::Uuid::new_v4().to_string()).unwrap().rows[0][0].as_deref(),Some("2"));
        let replacement="SELECT ID, Amount + 1 AS Amount FROM \"people.csv\" ORDER BY ID";
        crate::notebook::update_block_inner(path,sql_block_id,replacement,Some("sql")).unwrap();
        crate::analytics::run_notebook_sql_named_inner(path,"",sql_block_id,replacement,Some("base_values"),&control,uuid::Uuid::new_v4().to_string()).unwrap();
        let listed=crate::named_results::list(path).unwrap();
        assert!(listed.iter().any(|item|item.id==first_result.id && item.name.is_none() && item.stale));
        assert_eq!(crate::named_results::resolve(&db(path).unwrap(),&stable).unwrap().1.rows[0][1].as_deref(),Some("10"));
        assert_eq!(crate::named_results::resolve(&db(path).unwrap(),"base_values").unwrap().1.rows[0][1].as_deref(),Some("11"));
        assert_eq!(crate::analytics::run_notebook_sql_named_inner(path,"",sql_block_id,replacement,Some("bad-name"),&control,uuid::Uuid::new_v4().to_string()).unwrap_err().code,"invalid_result_name");
        assert_eq!(crate::named_results::resolve(&db(path).unwrap(),"base_values").unwrap().1.rows[0][1].as_deref(),Some("11"));
        let missing="SELECT * FROM absent_result";
        crate::notebook::update_block_inner(path,sql_block_id,missing,Some("sql")).unwrap();
        assert_eq!(crate::analytics::run_notebook_sql_inner(path,"",sql_block_id,missing,&control,uuid::Uuid::new_v4().to_string()).unwrap_err().code,"dataset_missing");
        std::fs::write(&csv,"ID,Amount\n1,99\n").unwrap();
        assert!(crate::named_results::list(path).unwrap().iter().any(|item|item.name.as_deref()==Some("base_values") && item.stale));
        crate::named_results::release(path,&first_result.id).unwrap();
        assert_eq!(crate::named_results::resolve(&db(path).unwrap(),&stable).unwrap_err().code,"result_unavailable");
        assert!(!crate::named_results::explore(path).unwrap().iter().find(|item|item.result.id==first_result.id).unwrap().result.available);
        let doubled=crate::named_results::list(path).unwrap().into_iter().find(|item|item.name.as_deref()==Some("doubled")).unwrap();
        let hash:String=db(path).unwrap().query_row("SELECT payload_hash FROM named_results WHERE id=?1",[&doubled.id],|r|r.get(0)).unwrap();
        crate::code_outputs::clear(path,note_id,Some(py_block_id)).unwrap();
        crate::code_outputs::cleanup(path).unwrap();
        assert!(crate::named_results::resolve(&db(path).unwrap(),"doubled").is_ok());
        crate::named_results::release(path,&doubled.id).unwrap();
        crate::code_outputs::cleanup(path).unwrap();
        let retained:i64=db(path).unwrap().query_row("SELECT COUNT(*) FROM code_output_blobs WHERE hash=?1",[hash],|r|r.get(0)).unwrap();
        assert_eq!(retained,0);
        kernels.close(); std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn selected_dataset_and_sql_result_reach_real_kernel_as_dataframes() {
        let Ok(python)=std::env::var("DATAFORGE_TEST_PYTHON") else { return };
        let root=std::env::temp_dir().join(format!("dataforge-interop-test-{}",uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let project=crate::create_project_inner("Interop",root.to_str().unwrap()).unwrap();
        let path=Path::new(&project.project.path);
        let source=root.join("sample.csv");
        std::fs::write(&source,"Name,Value,Active\nAda,10,true\nBob,20,false\n").unwrap();
        let dataset=crate::register_csv_inner(path,source.to_str().unwrap()).unwrap();
        let lookup=root.join("lookup.csv");
        std::fs::write(&lookup,"Name,Weight\nAda,1.25\nBob,2.50\n").unwrap();
        let lookup_dataset=crate::register_csv_inner(path,lookup.to_str().unwrap()).unwrap();
        let note=serde_json::to_value(crate::notebook::create_notebook_inner(path,"Mixed").unwrap()).unwrap();
        let note_id=note["id"].as_str().unwrap();
        let sql="SELECT SUM(CAST(Value AS INTEGER)) AS total FROM source";
        let sql_block=serde_json::to_value(crate::notebook::add_block_inner(path,note_id,"code",sql,None,None,None,Some("sql")).unwrap()).unwrap();
        let control=crate::analytics::AnalyticsControl::default();
        let sql_result=crate::analytics::run_notebook_sql_inner(path,&dataset.id,sql_block["id"].as_str().unwrap(),sql,&control,uuid::Uuid::new_v4().to_string()).unwrap();
        let sql_id=serde_json::to_value(&sql_result).unwrap()["execution"]["id"].as_str().unwrap().to_string();
        let code="left_name='sample.csv'; right_name='lookup.csv'; a=dataforge.dataset(left_name); c=dataforge.dataset(right_name); b=dataforge.sql_result(); joined=a.merge(c,on='Name'); print(a['Value'].dtype, a['Active'].dtype, c['Weight'].dtype, b['total'].dtype, joined.iloc[0]['Weight'], a.iloc[0]['Value'] + b.iloc[0]['total'], a.attrs['dataforge']['source_fingerprint'], c.attrs['dataforge']['id'])";
        let block=serde_json::to_value(crate::notebook::add_block_inner(path,note_id,"code",code,None,None,None,Some("python")).unwrap()).unwrap();
        let block_id=block["id"].as_str().unwrap();
        let kernels=PythonKernels::default();
        let result=execute(&kernels,path,note_id,block_id,code,&python,&uuid::Uuid::new_v4().to_string(),None,Some(&sql_id),&control).unwrap();
        assert_eq!(result.status,"succeeded","{}",result.outputs.iter().map(|o|o.text.as_str()).collect::<Vec<_>>().join(" | "));
        assert!(result.outputs.iter().any(|o|o.kind=="stdout" && o.text.contains("Int64") && o.text.contains("boolean") && o.text.contains("1.25") && o.text.contains("40") && o.text.contains(&dataset.fingerprint) && o.text.contains(&lookup_dataset.id)));
        let parameters:String=db(path).unwrap().query_row("SELECT parameters FROM executions WHERE id=?1",[&result.execution_id],|r|r.get(0)).unwrap();
        let recorded:serde_json::Value=serde_json::from_str(&parameters).unwrap();
        assert_eq!(recorded["inputs"].as_array().unwrap().len(),3);
        assert!(recorded["inputs"].as_array().unwrap().iter().any(|input| input["id"]==dataset.id));
        assert!(recorded["inputs"].as_array().unwrap().iter().any(|input| input["id"]==lookup_dataset.id));
        assert!(recorded["inputs"].as_array().unwrap().iter().any(|input| input["id"]==sql_id));
        assert!(!parameters.contains(&project.project.path));
        assert_eq!(std::fs::read_to_string(&source).unwrap(),"Name,Value,Active\nAda,10,true\nBob,20,false\n");
        crate::notebook::update_block_inner(path,block_id,"dataforge.dataset('missing.csv')",Some("python")).unwrap();
        let missing=execute(&kernels,path,note_id,block_id,"dataforge.dataset('missing.csv')",&python,&uuid::Uuid::new_v4().to_string(),None,None,&control).unwrap();
        assert_eq!(missing.status,"failed");
        assert!(missing.outputs.iter().any(|o|o.text.contains("No registered dataset")));
        crate::notebook::update_block_inner(path,block_id,"dataforge.dataset()",Some("python")).unwrap();
        let cleared=execute(&kernels,path,note_id,block_id,"dataforge.dataset()",&python,&uuid::Uuid::new_v4().to_string(),None,None,&control).unwrap();
        assert_eq!(cleared.status,"failed");
        assert!(cleared.outputs.iter().any(|o|o.text.contains("Dataset unavailable or ambiguous")));
        assert!(crate::code_outputs::sql_for_python(path,"missing").is_err());
        let large=root.join("many.csv");
        std::fs::write(&large,format!("Value\n{}",(0..2000).map(|_|format!("{}\n","x".repeat(5000))).collect::<String>())).unwrap();
        let large_dataset=crate::register_csv_inner(path,large.to_str().unwrap()).unwrap();
        assert_eq!(crate::analytics::dataset_for_python(path,&large_dataset.id,&control).unwrap_err().code,"result_limit");
        crate::notebook::update_block_inner(path,block_id,"dataforge.dataset('many.csv')",Some("python")).unwrap();
        let limited=execute(&kernels,path,note_id,block_id,"dataforge.dataset('many.csv')",&python,&uuid::Uuid::new_v4().to_string(),None,None,&control).unwrap();
        assert_eq!(limited.status,"failed");
        assert!(limited.outputs.iter().any(|o|o.text.contains("8 MiB")));
        let mut combined_code=String::new();
        for index in 0..5 {
            let name=format!("bulk{index}.csv");
            let file=root.join(&name);
            std::fs::write(&file,format!("Text\n{}",(0..1000).map(|_|format!("{}\n","x".repeat(3500))).collect::<String>())).unwrap();
            crate::register_csv_inner(path,file.to_str().unwrap()).unwrap();
            combined_code.push_str(&format!("t{index}=dataforge.dataset('{name}')\n"));
        }
        crate::notebook::update_block_inner(path,block_id,&combined_code,Some("python")).unwrap();
        let combined=execute(&kernels,path,note_id,block_id,&combined_code,&python,&uuid::Uuid::new_v4().to_string(),None,None,&control).unwrap();
        assert_eq!(combined.status,"failed");
        assert!(combined.outputs.iter().any(|o|o.text.contains("16 MiB combined Python transfer budget")));
        std::fs::write(&source,"Name,Value,Active\nChanged,99,true\n").unwrap();
        assert_eq!(crate::analytics::dataset_for_python(path,&dataset.id,&control).err().unwrap().code,"dataset_unavailable");
        kernels.close(); std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn large_join_flows_sql_to_python_and_back_without_using_the_preview() {
        let Ok(python)=std::env::var("DATAFORGE_TEST_PYTHON") else { return };
        let root=std::env::temp_dir().join(format!("dataforge-large-interop-{}",uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let project=crate::create_project_inner("LargeInterop",root.to_str().unwrap()).unwrap();
        let path=Path::new(&project.project.path);
        let left=root.join("left.csv"); let right=root.join("right.csv");
        let mut left_csv=String::from("ID,Amount,Active\n"); let mut right_csv=String::from("ID,Weight,Label\n");
        let label="x".repeat(1000);
        for id in 0..1500 { left_csv.push_str(&format!("{id},1.25,{}\n",id%2==0)); right_csv.push_str(&format!("{id},2.50,{}\n",if id==0 {"Café"} else {&label})); }
        std::fs::write(&left,left_csv).unwrap(); std::fs::write(&right,right_csv).unwrap();
        crate::register_csv_inner(path,left.to_str().unwrap()).unwrap();
        crate::register_csv_inner(path,right.to_str().unwrap()).unwrap();
        let note=serde_json::to_value(crate::notebook::create_notebook_inner(path,"Large").unwrap()).unwrap();
        let note_id=note["id"].as_str().unwrap();
        let sql="SELECT l.ID,l.Amount,l.Active,r.Weight,r.Label FROM \"left.csv\" l JOIN \"right.csv\" r ON l.ID=r.ID ORDER BY l.ID";
        let sql_block=serde_json::to_value(crate::notebook::add_block_inner(path,note_id,"code",sql,None,None,None,Some("sql")).unwrap()).unwrap();
        let sql_block_id=sql_block["id"].as_str().unwrap();
        let control=crate::analytics::AnalyticsControl::default();
        let joined=crate::analytics::run_notebook_sql_named_inner(path,"",sql_block_id,sql,Some("joined_data"),&control,uuid::Uuid::new_v4().to_string()).unwrap();
        assert_eq!(joined.rows.len(),200); assert_eq!(joined.total_rows,Some(1500)); assert!(joined.has_more);
        let complete=crate::named_results::resolve(&db(path).unwrap(),"joined_data").unwrap().1;
        assert_eq!(complete.rows.len(),1500); assert_eq!(complete.rows[0][4].as_deref(),Some("Café")); assert_eq!(complete.rows[1][4].as_ref().unwrap().len(),1000);
        assert!(serde_json::to_vec(&complete).unwrap().len()>1024*1024);
        let code="left_name='left.csv'; right_name='right.csv'; left=dataforge.dataset(left_name); right=dataforge.dataset(right_name); assert len(left.merge(right,on='ID'))==1500; name='joined_data'; frame=dataforge.result(name); assert len(frame)==1500; assert frame.Label.iloc[0]=='Café'; assert str(frame.ID.dtype)=='Int64'; assert str(frame.Active.dtype)=='boolean'; assert str(frame.Amount.iloc[0])=='1.25'; assert frame.attrs['dataforge']['extent']=='complete'; dataforge.publish('python_large',frame.assign(Double=frame.Amount*2)); print(len(frame))";
        let py_block=serde_json::to_value(crate::notebook::add_block_inner(path,note_id,"code",code,None,None,None,Some("python")).unwrap()).unwrap();
        let kernels=PythonKernels::default();
        let result=execute(&kernels,path,note_id,py_block["id"].as_str().unwrap(),code,&python,&uuid::Uuid::new_v4().to_string(),None,None,&control).unwrap();
        assert_eq!(result.status,"succeeded","{:?}",result.outputs.iter().map(|o|o.text.as_str()).collect::<Vec<_>>());
        assert!(result.outputs.iter().any(|o|o.text.contains("1500")));
        let parameters:String=db(path).unwrap().query_row("SELECT parameters FROM executions WHERE id=?1",[&result.execution_id],|row|row.get(0)).unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(&parameters).unwrap()["inputs"].as_array().unwrap().len(),3);
        assert_eq!(crate::named_results::resolve(&db(path).unwrap(),"python_large").unwrap().1.rows.len(),1500);
        let final_sql="SELECT COUNT(*) AS n,SUM(p.Double) AS total FROM python_large p JOIN joined_data j ON p.ID=j.ID";
        crate::notebook::update_block_inner(path,sql_block_id,final_sql,Some("sql")).unwrap();
        let final_result=crate::analytics::run_notebook_sql_named_inner(path,"",sql_block_id,final_sql,Some("final_large"),&control,uuid::Uuid::new_v4().to_string()).unwrap();
        assert_eq!(final_result.rows[0][0].as_deref(),Some("1500"));
        assert_eq!(final_result.rows[0][1].as_deref(),Some("3750"));
        kernels.close(); std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn completion_reply_timeout_does_not_steal_the_next_run_reply() {
        let (send, receive) = mpsc::channel();
        let expired = Instant::now() - Duration::from_millis(1);
        assert!(response(&receive, "completion:old", Some(expired)).unwrap().is_none());
        for (id, status) in [("completion:old", "completed"), ("run", "succeeded")] {
            let frame = serde_json::from_value(serde_json::json!({"version":3,"id":id,"status":status})).unwrap();
            send.send(Ok(frame)).unwrap();
        }
        assert_eq!(response(&receive, "run", None).unwrap().unwrap().status, "succeeded");
        assert!(valid_identifier("变量"));
        assert!(valid_identifier("e\u{301}"));
        assert!(!valid_identifier("variable.method"));
    }

    #[test]
    fn python_completion_reads_only_the_current_idle_kernel() {
        let Ok(python) = std::env::var("DATAFORGE_TEST_PYTHON") else { return };
        let root = std::env::temp_dir().join(format!("dataforge-python-completion-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let created = crate::create_project_inner("Completion", root.to_str().unwrap()).unwrap();
        let path = Path::new(&created.project.path);
        let project = ProjectSession::new(path.into(), created.project.id);
        let notebook = serde_json::to_value(crate::notebook::create_notebook_inner(path, "Completion").unwrap()).unwrap();
        let notebook_id = notebook["id"].as_str().unwrap();
        let code = r#"
import math
import pandas as pd
hooks = []
class Probe:
    def __getattr__(self, name):
        hooks.append(name)
        raise AttributeError
    def __dir__(self):
        hooks.append("dir")
        return []
    def count(self, amount=1):
        """Count a probe value."""
        hooks.append("count")
    @property
    def cost(self):
        hooks.append("cost")
probe = Probe()
completion_value = 4
frame = pd.DataFrame({"Order total": [1], "quantity": [2]})
"#;
        let block = serde_json::to_value(crate::notebook::add_block_inner(path, notebook_id, "code", code, None, None, None, Some("python")).unwrap()).unwrap();
        let block_id = block["id"].as_str().unwrap();
        let kernels = PythonKernels::default();
        let control = crate::analytics::AnalyticsControl::default();
        let run = |source| {
            execute(&kernels, path, notebook_id, block_id, source, &python, &Uuid::new_v4().to_string(), None, None, &control).unwrap()
        };
        let query = |generation, mode, target, prefix| kernels.complete(&project, notebook_id, &python, generation, mode, target, prefix);
        let variables = |generation| kernels.variables(&project, notebook_id, &python, generation);
        assert!(query(Uuid::new_v4(), CompletionMode::Names, None, "").generation.is_none());
        assert!(variables(Uuid::new_v4()).generation.is_none());
        assert_eq!(kernels.status(notebook_id).status, "stopped");
        assert_eq!(run(code).status, "succeeded");

        let old_generation = Uuid::parse_str(&kernels.status(notebook_id).generation.unwrap()).unwrap();
        let contains = |reply: PythonCompletion, name: &str, kind| {
            assert_eq!(reply.generation.as_deref(), Some(old_generation.to_string().as_str()));
            assert!(reply.items.iter().any(|item| item.name == name && item.kind == kind), "{:?}", reply.items);
        };
        contains(query(old_generation, CompletionMode::Names, None, "completion_"), "completion_value", CompletionKind::Variable);
        contains(query(old_generation, CompletionMode::Names, None, "mat"), "math", CompletionKind::Module);
        contains(query(old_generation, CompletionMode::Members, Some("math"), "sq"), "sqrt", CompletionKind::Method);
        contains(query(old_generation, CompletionMode::Members, Some("probe"), "co"), "count", CompletionKind::Method);
        contains(query(old_generation, CompletionMode::Members, Some("probe"), "co"), "cost", CompletionKind::Property);
        contains(query(old_generation, CompletionMode::Columns, Some("frame"), "Order "), "Order total", CompletionKind::Column);

        let symbol = |generation, target, name| kernels.symbol(&project, notebook_id, &python, generation, target, name);
        let inspected = serde_json::to_value(symbol(old_generation, Some("probe"), "count")).unwrap();
        assert_eq!(inspected, serde_json::json!({
            "generation": old_generation.to_string(),
            "symbol": {"name":"count", "documentation":"Count a probe value.",
                "parameters":[{"name":"amount", "kind":"positional_or_keyword", "optional":true}]},
        }));
        let snapshot = variables(old_generation);
        assert_eq!(snapshot.generation.as_deref(), Some(old_generation.to_string().as_str()));
        let lookup = |name: &str| snapshot.summary.variables.iter().find(|entry| entry.name == name).unwrap();
        assert_eq!(lookup("completion_value").scalar.as_deref(), Some("4"));
        assert_eq!(lookup("hooks").length, Some(0));
        assert_eq!(lookup("frame").dimensions.as_deref(), Some([1, 2].as_slice()));
        assert_eq!(lookup("probe").type_name, "Probe");
        assert_eq!(lookup("probe").scalar, None);
        assert!(!snapshot.summary.truncated);
        assert!(symbol(old_generation, Some("probe"), "cost").symbol.is_none());
        assert!(symbol(old_generation, Some("probe.count()"), "cost").generation.is_none());
        assert!(query(old_generation, CompletionMode::Members, Some("probe.count()"), "").items.is_empty());
        assert!(kernels.complete(&project, "other-notebook", &python, old_generation, CompletionMode::Names, None, "").generation.is_none());
        assert!(kernels.complete(&project, notebook_id, "other-python", old_generation, CompletionMode::Names, None, "").generation.is_none());
        let foreign = ProjectSession::new(root.join("other"), "other-project".into());
        assert!(kernels.complete(&foreign, notebook_id, &python, old_generation, CompletionMode::Names, None, "").generation.is_none());
        assert!(kernels.variables(&foreign, notebook_id, &python, old_generation).generation.is_none());
        assert!(kernels.variables(&project, "other-notebook", &python, old_generation).generation.is_none());
        assert!(kernels.variables(&project, notebook_id, "other-python", old_generation).generation.is_none());

        let check = "assert hooks == []\nimport time\ntime.sleep(2)";
        crate::notebook::update_block_inner(path, block_id, check, Some("python")).unwrap();
        std::thread::scope(|scope| {
            let execution = scope.spawn(|| run(check));
            let until = Instant::now() + Duration::from_secs(5);
            let current = loop {
                let runtime = kernels.status(notebook_id);
                if runtime.status == "running" {
                    if let Some(current) = runtime.generation.and_then(|value| Uuid::parse_str(&value).ok()).filter(|value| *value != old_generation) {
                        break current;
                    }
                }
                assert!(Instant::now() < until, "The explicit run did not claim the kernel.");
                std::thread::sleep(Duration::from_millis(10));
            };
            assert!(query(current, CompletionMode::Names, None, "completion_").generation.is_none());
            assert!(symbol(current, Some("probe"), "count").generation.is_none());
            assert!(variables(current).generation.is_none());
            assert_eq!(execution.join().unwrap().status, "succeeded");
        });
        assert!(query(old_generation, CompletionMode::Names, None, "").generation.is_none());
        kernels.restart(notebook_id).unwrap();
        let restarted = Uuid::parse_str(&kernels.status(notebook_id).generation.unwrap()).unwrap();
        assert_ne!(restarted, old_generation);
        assert!(query(restarted, CompletionMode::Names, None, "completion_").items.is_empty());
        assert!(symbol(old_generation, Some("probe"), "count").generation.is_none());
        assert!(symbol(restarted, Some("probe"), "count").symbol.is_none());
        assert!(variables(old_generation).generation.is_none());
        let fresh = variables(restarted);
        assert_eq!(fresh.generation.as_deref(), Some(restarted.to_string().as_str()));
        assert!(fresh.summary.variables.is_empty());
        assert_eq!(db(path).unwrap().query_row("SELECT COUNT(*) FROM executions", [], |row| row.get::<_, i64>(0)).unwrap(), 2);
        project.close().unwrap();
        assert!(query(restarted, CompletionMode::Names, None, "").generation.is_none());
        assert!(variables(restarted).generation.is_none());
        kernels.close();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn trusted_python_kernel_persists_state_and_execution_history() {
        let Ok(python) = std::env::var("DATAFORGE_TEST_PYTHON") else { return };
        let root = std::env::temp_dir().join(format!("dataforge-python-test-{}",uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let project = crate::create_project_inner("Python",root.to_str().unwrap()).unwrap();
        let path = Path::new(&project.project.path);
        let notebook = serde_json::to_value(crate::notebook::create_notebook_inner(path,"Kernel").unwrap()).unwrap();
        let notebook_id = notebook["id"].as_str().unwrap();
        let code = "value = 4\nprint('hello')\nvalue";
        let block = serde_json::to_value(crate::notebook::add_block_inner(path,notebook_id,"code",code,None,None,None,Some("python")).unwrap()).unwrap();
        let block_id = block["id"].as_str().unwrap();
        let kernels = PythonKernels::default();
        let control = crate::analytics::AnalyticsControl::default();
        assert_eq!(kernels.status(notebook_id).status,"stopped");
        let first = execute(&kernels,path,notebook_id,block_id,code,&python,&uuid::Uuid::new_v4().to_string(),None,None,&control).unwrap();
        assert_eq!(first.status,"succeeded"); assert_eq!(first.count,Some(1));
        assert_eq!(kernels.status(notebook_id).status,"idle");
        assert!(first.outputs.iter().any(|item|item.kind=="stdout" && item.text.contains("hello")));
        let restored = crate::code_outputs::load(path,notebook_id).unwrap();
        assert_eq!(restored.len(),1);
        assert_eq!(restored[0].execution_id,first.execution_id);
        assert_eq!(restored[0].code,code);
        assert!(restored[0].value["outputs"].as_array().unwrap().iter().any(|item|item["text"].as_str().is_some_and(|text|text.contains("hello"))));
        crate::notebook::update_block_inner(path,block_id,"value + 3",Some("python")).unwrap();
        let second = execute(&kernels,path,notebook_id,block_id,"value + 3",&python,&uuid::Uuid::new_v4().to_string(),None,None,&control).unwrap();
        assert_eq!(second.count,Some(2)); assert!(second.outputs.iter().any(|item|item.kind=="result" && item.text.contains('7')));
        let rich = "import pandas as pd,base64\nfrom IPython.display import display,Image\ndisplay(pd.DataFrame({'name':['Ada']}))\ndisplay(Image(data=base64.b64decode('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/dS8AAAAASUVORK5CYII='),format='png'))";
        crate::notebook::update_block_inner(path,block_id,rich,Some("python")).unwrap();
        let rich_result = execute(&kernels,path,notebook_id,block_id,rich,&python,&uuid::Uuid::new_v4().to_string(),None,None,&control).unwrap();
        assert_eq!(rich_result.status,"succeeded");
        assert!(rich_result.outputs.iter().any(|item|item.kind=="table" && item.rows.as_ref().is_some_and(|rows| rows.iter().flatten().any(|cell|cell=="Ada"))));
        assert!(rich_result.outputs.iter().any(|item|item.kind=="image" && item.mime.as_deref()==Some("image/png")));
        let restored = crate::code_outputs::load(path,notebook_id).unwrap();
        assert_eq!(restored[0].execution_id,rich_result.execution_id);
        assert!(restored[0].value["outputs"].as_array().unwrap().iter().any(|item|item["kind"]=="table"));
        assert!(restored[0].value["outputs"].as_array().unwrap().iter().any(|item|item["kind"]=="image"));
        crate::notebook::update_block_inner(path,block_id,"import time; time.sleep(10)",Some("python")).unwrap();
        std::thread::scope(|scope| {
            let task = scope.spawn(||execute(&kernels,path,notebook_id,block_id,"import time; time.sleep(10)",&python,&uuid::Uuid::new_v4().to_string(),None,None,&control));
            let until = Instant::now()+Duration::from_secs(5);
            while !kernels.is_running() && Instant::now()<until { std::thread::sleep(Duration::from_millis(20)); }
            assert!(kernels.is_running());
            assert_eq!(kernels.status(notebook_id).status,"running");
            std::thread::sleep(Duration::from_millis(500));
            kernels.interrupt(notebook_id).unwrap();
            assert_eq!(task.join().unwrap().unwrap().status,"interrupted");
        });
        kernels.restart(notebook_id).unwrap();
        assert_eq!(kernels.status(notebook_id).status,"idle");
        crate::notebook::update_block_inner(path,block_id,"value + 3",Some("python")).unwrap();
        let third = execute(&kernels,path,notebook_id,block_id,"value + 3",&python,&uuid::Uuid::new_v4().to_string(),None,None,&control).unwrap();
        assert_eq!(third.status,"failed"); assert_eq!(third.count,Some(1));
        let count:i64 = db(path).unwrap().query_row("SELECT COUNT(*) FROM executions WHERE operation_type='python'",[],|r|r.get(0)).unwrap();
        assert_eq!(count,5);
        kernels.close(); assert_eq!(kernels.status(notebook_id).status,"stopped"); std::fs::remove_dir_all(root).unwrap();
    }
}

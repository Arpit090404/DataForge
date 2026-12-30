use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::process::Process;
use crate::conversation_rpc::AppServer;
use crate::{error, Result};

#[cfg(test)]
#[path = "audit_advisory_codex_admission_pilot.rs"]
mod admission_pilot;

const CHATGPT_BASE: &str = "https://chatgpt.com/backend-api/";
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_RPC_BYTES: u64 = 512 * 1024;
const MAX_BINARY_BYTES: u64 = 512 * 1024 * 1024;
const MIN_REMAINING_PERCENT: f64 = 15.0;
const DISABLED_FEATURES: &[&str] = &[
    "apps", "browser_use", "in_app_browser", "hooks", "plugins", "memories", "multi_agent",
    "multi_agent_v2", "shell_tool", "shell_snapshot", "unified_exec", "code_mode", "goals",
    "image_generation", "view_image", "skill_mcp_dependency_install", "skill_search", "standalone_web_search",
];
const BASE_CONFIG: &[&str] = &[
    r#"approval_policy="never""#,
    r#"sandbox_mode="read-only""#,
    r#"model_reasoning_effort="low""#,
    r#"service_tier="default""#,
    r#"web_search="disabled""#,
    r#"shell_environment_policy.inherit="none""#,
    r#"history.persistence="none""#,
    "allow_login_shell=false",
    "project_doc_max_bytes=0",
    "analytics.enabled=false",
    "check_for_update_on_startup=false",
    "feedback.enabled=false",
    r#"otel.exporter="none""#,
    r#"otel.trace_exporter="none""#,
    r#"otel.metrics_exporter="none""#,
    "notify=[]",
];
const CHAT_DISABLED_FEATURES: &[&str] = &["remote_control"];
const CHAT_INSTRUCTION_KEYS: &[&str] = &[
    "model_instructions_file", "developer_instructions", "experimental_instructions_file",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Authentication {
    Chatgpt,
    ApiKey,
    SignedOut,
    Unsupported,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Route {
    NativeChatgpt,
    ApiKey,
    Custom,
    Unknown,
}

#[derive(Serialize)]
pub(crate) struct Diagnostic {
    installed: bool,
    version: Option<String>,
    authentication: Authentication,
    route: Route,
    restrictive_options_verified: bool,
    global_instructions_present: bool,
    usage_safeguards_passed: bool,
    blocking_reasons: Vec<BlockReason>,
    audit_blocking_reasons: Vec<BlockReason>,
    review_override_enabled: bool,
    usage_windows: Vec<UsageWindow>,
    models: Vec<ModelChoice>,
    catalog_status: CatalogStatus,
    harness_id: Option<String>,
    #[serde(skip)]
    account_identity: Option<[u8; 32]>,
    #[serde(rename = "executable_path", serialize_with = "serialize_executable_path")]
    executable: Option<PathBuf>,
    #[serde(skip)]
    auth_store: Option<&'static str>,
    #[serde(skip)]
    environment: Vec<(OsString, OsString)>,
}

fn serialize_executable_path<S: serde::Serializer>(path: &Option<PathBuf>, serializer: S) -> std::result::Result<S::Ok, S::Error> {
    path.as_deref().map(crate::shown).serialize(serializer)
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct UsageWindow {
    limit_id: String,
    window: &'static str,
    used_percent: f64,
    duration_minutes: i64,
    resets_at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct ModelChoice {
    id: String,
    model: String,
    display_name: String,
    is_default: bool,
    supported_efforts: Vec<String>,
    default_effort: Option<String>,
    guarded_efforts: Vec<String>,
    effort_labels: BTreeMap<String, String>,
    effort_descriptions: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum CatalogStatus { Reported, Unavailable }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BlockReason {
    CliUnavailable, AuthenticationRequired, SubscriptionRouteRequired, ConfigurationUnsupported,
    AccountUnavailable, UsageMissing, UsageStale, AllowanceLow, PurchasedCreditsAvailable,
    ModelCatalogUnavailable, ModelSelectionRequired, AutomaticReloadConfirmationRequired,
    ReviewInProgress,
}

impl BlockReason {
    pub(super) fn code(self) -> &'static str {
        match self {
            Self::CliUnavailable => "audit_provider_cli_unavailable",
            Self::AuthenticationRequired => "audit_provider_authentication_required",
            Self::SubscriptionRouteRequired => "audit_provider_subscription_route_required",
            Self::ConfigurationUnsupported => "audit_provider_configuration_unsupported",
            Self::AccountUnavailable => "audit_provider_account_unavailable",
            Self::UsageMissing => "audit_provider_usage_missing",
            Self::UsageStale => "audit_provider_usage_stale",
            Self::AllowanceLow => "audit_provider_allowance_low",
            Self::PurchasedCreditsAvailable => "audit_provider_purchased_credits_available",
            Self::ModelCatalogUnavailable => "audit_provider_model_catalog_unavailable",
            Self::ModelSelectionRequired => "audit_provider_model_selection_required",
            Self::AutomaticReloadConfirmationRequired => "audit_provider_reload_confirmation_required",
            Self::ReviewInProgress => "audit_provider_review_in_progress",
        }
    }
}

impl Diagnostic {
    pub(super) fn harness_id(&self) -> Option<&str> {
        self.harness_id.as_deref()
    }

    pub(super) fn account_identity(&self) -> Option<[u8; 32]> { self.account_identity }

    pub(super) fn admission_block(&self) -> Option<BlockReason> {
        self.blocking_reasons.first().copied()
    }

    pub(super) fn audit_admission_block(&self) -> Option<BlockReason> {
        self.audit_blocking_reasons.first().copied()
    }

    pub(super) fn review_override_enabled(&self) -> bool { self.review_override_enabled }

    fn add_blocker(&mut self, reason: BlockReason) {
        self.blocking_reasons.push(reason);
        self.audit_blocking_reasons.push(reason);
    }

    pub(super) fn supports_model(&self, selected: &str) -> bool {
        self.models.iter().any(|choice| choice.model == selected && choice.guarded_efforts.iter().any(|effort| effort == "low"))
    }

    pub(super) fn catalog_reported(&self) -> bool {
        matches!(self.catalog_status, CatalogStatus::Reported)
    }
}

fn account_identity(account: &Value, usage: Option<&Value>) -> Option<[u8; 32]> {
    let account = &account["account"];
    if account["type"] != "chatgpt" { return None; }
    let email = account["email"].as_str().map(|value| value.trim().to_ascii_lowercase());
    let fields = [
        account["id"].as_str(),
        usage.and_then(|value| value["accountId"].as_str()),
        email.as_deref(),
    ].map(|field| field.filter(|value| !value.trim().is_empty() && value.len() <= 320));
    if fields.iter().all(Option::is_none) { return None; }
    let mut hash = Sha256::new();
    hash.update(b"dataforge-advisory-account-v1\0");
    // A change of workspace can matter even when the signed-in email is unchanged.
    let workspace = account["workspaceName"].as_str().filter(|value| !value.trim().is_empty() && value.len() <= 320);
    for field in fields.into_iter().chain([workspace]) {
        let bytes = field.unwrap_or_default().as_bytes();
        hash.update((bytes.len() as u16).to_le_bytes());
        hash.update(bytes);
    }
    Some(hash.finalize().into())
}

fn trusted_path() -> Vec<PathBuf> {
    let Some(path) = env::var_os("PATH") else { return Vec::new() };
    let cwd = env::current_dir().ok().and_then(|dir| dir.canonicalize().ok());
    env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .filter_map(|dir| dir.canonicalize().ok())
        .filter(|dir| Some(dir) != cwd.as_ref())
        .collect()
}

#[cfg(windows)]
fn windows_npm_binary(root: &Path) -> Option<PathBuf> {
    let (package, target) = match env::consts::ARCH {
        "x86_64" => ("codex-win32-x64", "x86_64-pc-windows-msvc"),
        "aarch64" => ("codex-win32-arm64", "aarch64-pc-windows-msvc"),
        _ => return None,
    };
    let packages = root.join("node_modules").join("@openai");
    [packages.join("codex").join("node_modules").join("@openai"), packages]
        .into_iter()
        .map(|dir| dir.join(package).join("vendor").join(target).join("bin").join("codex.exe"))
        .find_map(native_file)
}

fn native_file(path: PathBuf) -> Option<PathBuf> {
    let path = path.canonicalize().ok()?;
    (path.is_file() && path.file_name().is_some_and(|name| {
        name.eq_ignore_ascii_case(if cfg!(windows) { "codex.exe" } else { "codex" })
    })).then_some(path)
}

fn locate(path: &[PathBuf]) -> Option<PathBuf> {
    let basename = if cfg!(windows) { "codex.exe" } else { "codex" };
    for dir in path {
        if let Some(binary) = native_file(dir.join(basename)) {
            return Some(binary);
        }
        #[cfg(windows)]
        if let Some(binary) = windows_npm_binary(dir) {
            return Some(binary);
        }
    }
    #[cfg(windows)]
    if let Some(appdata) = env::var_os("APPDATA").map(PathBuf::from).filter(|p| p.is_absolute()) {
        return windows_npm_binary(&appdata.join("npm"));
    }
    None
}

fn environment(path: &[PathBuf]) -> Vec<(OsString, OsString)> {
    let mut allowed = Vec::new();
    for key in [
        "HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "SystemRoot", "WINDIR", "ProgramData",
        "ProgramFiles", "ProgramFiles(x86)", "TEMP", "TMP", "TMPDIR", "CODEX_HOME",
    ] {
        if let Some(value) = env::var_os(key).filter(|value| Path::new(value).is_absolute()) {
            allowed.push((key.into(), value));
        }
    }
    if let Ok(path) = env::join_paths(path) {
        allowed.push(("PATH".into(), path));
    }
    if !allowed.iter().any(|(key, _)| key == "CODEX_HOME") {
        let home_key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        if let Some((_, home)) = allowed.iter().find(|(key, _)| key == home_key) {
            let codex_home = PathBuf::from(home).join(".codex");
            if codex_home.is_dir() {
                allowed.push(("CODEX_HOME".into(), codex_home.into_os_string()));
            }
        }
    }
    allowed
}

fn command(binary: &Path, environment: &[(OsString, OsString)], scratch: &Path) -> Command {
    let mut command = Command::new(binary);
    command
        .env_clear()
        .envs(environment.iter().map(|(key, value)| (key, value)))
        .current_dir(scratch);
    command
}

fn restrictive_config(command: &mut Command) {
    restrictive_config_with_effort(command, "low");
}

fn restrictive_config_with_effort(command: &mut Command, effort: &str) {
    for config in BASE_CONFIG {
        if !config.starts_with("model_reasoning_effort=") { command.args(["--config", config]); }
    }
    command.args(["--config", &format!("model_reasoning_effort=\"{effort}\"")]);
    for name in DISABLED_FEATURES {
        command.args(["--disable", name]);
    }
    command.args(["--enable", "skip_host_skill_discovery"]);
}

struct ProbeDirectory(PathBuf);

impl ProbeDirectory {
    fn create() -> Result<Self> {
        let path = env::temp_dir().join(format!("dataforge-codex-probe-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path)
            .map_err(|_| error("audit_provider_probe", "Codex diagnostics could not create a scratch directory."))?;
        Ok(Self(path))
    }
}

impl Drop for ProbeDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn probe_io<T: Send + 'static>(
    mut command: Command,
    read: impl FnOnce(ChildStdin, ChildStdout) -> io::Result<T> + Send + 'static,
    require_exit: bool,
) -> Option<T> {
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut process = Process::spawn(&mut command).ok()?;
    let stdin = process.child.stdin.take()?;
    let stdout = process.child.stdout.take()?;
    let (send, receive) = mpsc::sync_channel(1);
    let worker = thread::spawn(move || {
        let _ = send.send(read(stdin, stdout));
    });
    let deadline = Instant::now() + PROBE_TIMEOUT;
    let response = receive.recv_timeout(PROBE_TIMEOUT).ok().and_then(io::Result::ok);
    let finished = !require_exit || (response.is_some() && loop {
        match process.child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            _ => break false,
        }
    });
    process.terminate();
    let _ = worker.join();
    if finished { response } else { None }
}

fn cli_version(mut command: Command) -> Option<String> {
    command.arg("--version");
    let version = probe_io(command, |stdin, stdout| {
        drop(stdin);
        let mut output = String::new();
        stdout.take(128).read_to_string(&mut output)?;
        Ok(output)
    }, true)?;
    let version = version.trim().strip_prefix("codex-cli ")?;
    (version.len() <= 48 && version.starts_with(|c: char| c.is_ascii_digit()) &&
        version.bytes().all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b)))
        .then(|| version.to_owned())
}

fn rpc_write(stdin: &mut impl Write, value: Value) -> io::Result<()> {
    serde_json::to_writer(&mut *stdin, &value)?;
    stdin.write_all(b"\n")?;
    stdin.flush()
}

fn invalid() -> io::Error { io::Error::new(io::ErrorKind::InvalidData, "Invalid Codex diagnostic response") }

fn rpc_response(output: &mut impl BufRead, id: u64) -> io::Result<Value> {
    loop {
        let mut line = Vec::new();
        if output.read_until(b'\n', &mut line)? == 0 || line.last() != Some(&b'\n') {
            return Err(invalid());
        }
        let mut value: Value = serde_json::from_slice(&line)?;
        if value.get("id").is_none() && value["method"].is_string() {
            continue;
        }
        if value["id"] != id || value.get("error").is_some() {
            return Err(invalid());
        }
        return value.as_object_mut().and_then(|value| value.remove("result"))
            .filter(Value::is_object).ok_or_else(invalid);
    }
}

fn app_server_status(mut command: Command) -> Option<(Value, Value, Value, Option<Value>, Option<Vec<ModelChoice>>)> {
    command.args(["app-server", "--stdio"]);
    restrictive_config(&mut command);
    probe_io(command, |mut stdin, stdout| {
        let mut output = BufReader::new(stdout.take(MAX_RPC_BYTES));
        rpc_write(&mut stdin, json!({"method":"initialize","id":1,"params":{
            "clientInfo":{"name":"dataforge","title":"DataForge","version":env!("CARGO_PKG_VERSION")}
        }}))?;
        rpc_response(&mut output, 1)?;
        rpc_write(&mut stdin, json!({"method":"initialized"}))?;
        rpc_write(&mut stdin, json!({"method":"account/read","id":2,"params":{"refreshToken":false}}))?;
        let account = rpc_response(&mut output, 2)?;
        rpc_write(&mut stdin, json!({"method":"config/read","id":3,"params":{"includeLayers":true}}))?;
        let config = rpc_response(&mut output, 3)?;
        rpc_write(&mut stdin, json!({"method":"configRequirements/read","id":4,"params":{}}))?;
        let requirements = rpc_response(&mut output, 4)?;
        rpc_write(&mut stdin, json!({"method":"account/rateLimits/read","id":5,"params":{}}))?;
        let usage = rpc_response(&mut output, 5).ok();
        // The dispatched CLI ignores user config, so a configured catalog file cannot supply its capabilities.
        let models = if config["config"]["model_catalog_json"].is_null() {
            read_model_catalog(&mut stdin, &mut output).ok()
        } else {
            None
        };
        Ok((account, config, requirements, usage, models))
    }, false)
}

fn read_model_catalog(input: &mut impl Write, output: &mut impl BufRead) -> io::Result<Vec<ModelChoice>> {
    let mut models = Vec::new();
    let mut cursor: Option<String> = None;
    for id in 6..10 {
        let mut params = json!({"limit":100,"includeHidden":false});
        if let Some(cursor) = &cursor { params["cursor"] = json!(cursor); }
        rpc_write(&mut *input, json!({"method":"model/list","id":id,"params":params}))?;
        let result = rpc_response(output, id)?;
        let rows = result["data"].as_array().filter(|rows| rows.len() <= 100)
            .ok_or_else(invalid)?;
        for choice in model_choices(rows) {
            if models.iter().any(|prior: &ModelChoice| prior.model == choice.model) {
                return Err(invalid());
            }
            models.push(choice);
        }
        match &result["nextCursor"] {
            Value::Null => return Ok(models),
            Value::String(next) if !next.is_empty() && next.len() <= 2048 && cursor.as_ref() != Some(next) => cursor = Some(next.clone()),
            _ => return Err(invalid()),
        }
    }
    Err(invalid())
}

fn usage_windows(usage: &Value) -> Vec<UsageWindow> {
    let mut windows = Vec::new();
    let buckets = usage["rateLimitsByLimitId"].as_object();
    let mut snapshots = if buckets.is_some_and(|buckets| buckets.contains_key("codex")) {
        Vec::new()
    } else { vec![("codex".to_string(), &usage["rateLimits"])] };
    if let Some(buckets) = buckets {
        snapshots.extend(buckets.iter().map(|(id, snapshot)| (id.clone(), snapshot)));
    }
    for (limit_id, snapshot) in snapshots {
        for key in ["primary", "secondary"] {
            let window = &snapshot[key];
            if let (Some(used_percent), Some(duration_minutes), Some(resets_at)) =
                (window["usedPercent"].as_f64(), window["windowDurationMins"].as_i64(), window["resetsAt"].as_i64()) {
                windows.push(UsageWindow { limit_id: limit_id.clone(), window: key, used_percent, duration_minutes, resets_at });
            }
        }
    }
    windows
}

pub(crate) fn valid_chat_effort(effort: &str) -> bool {
    // Ultra enables delegation and Persistent changes the bounded single-turn execution policy.
    !matches!(effort, "ultra" | "persistent") && !effort.is_empty() && effort.len() <= 32 &&
        effort.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

fn model_choices(data: &[Value]) -> Vec<ModelChoice> {
    data.iter().filter(|row| row["hidden"] == false)
        .filter_map(|row| {
            let model = row["model"].as_str()?;
            let id = row["id"].as_str().unwrap_or(model);
            let display_name = row["displayName"].as_str()?;
            let supported_efforts: Vec<String> = row["supportedReasoningEfforts"].as_array().into_iter().flatten()
                .filter_map(|option| option["reasoningEffort"].as_str())
                .filter(|effort| !effort.is_empty() && effort.len() <= 32)
                .map(str::to_owned).collect();
            let default_effort = row["defaultReasoningEffort"].as_str()
                .filter(|effort| !effort.is_empty() && effort.len() <= 32).map(str::to_owned);
            let guarded_efforts = supported_efforts.iter().filter(|effort| valid_chat_effort(effort)).cloned().collect();
            let details = |key: &str| row["supportedReasoningEfforts"].as_array().into_iter().flatten()
                .filter_map(|option| Some((option["reasoningEffort"].as_str()?, option[key].as_str()?)))
                .filter(|(effort, detail)| supported_efforts.iter().any(|value| value == effort) && !detail.is_empty() && detail.len() <= 512)
                .map(|(effort, detail)| (effort.into(), detail.into())).collect::<BTreeMap<String, String>>();
            let effort_labels = details("displayName");
            let effort_descriptions = details("description");
            (model.len() <= 80 && model.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                && model.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                && !id.is_empty() && id.len() <= 120 && !display_name.is_empty() && display_name.len() <= 100)
                .then(|| ModelChoice { id: id.into(), model: model.into(), display_name: display_name.into(),
                    is_default: row["isDefault"] == true, supported_efforts, default_effort, guarded_efforts, effort_labels, effort_descriptions })
        }).collect()
}

fn credit_block(credits: &Value) -> Option<BlockReason> {
    if !credits["hasCredits"].is_boolean() || !credits["unlimited"].is_boolean() {
        return Some(BlockReason::UsageMissing);
    }
    if credits["hasCredits"] == true || credits["unlimited"] == true {
        return Some(BlockReason::PurchasedCreditsAvailable);
    }
    match credits.get("balance") {
        Some(Value::Null) => None,
        Some(Value::String(balance)) => {
            let mut digits = 0;
            let mut dots = 0;
            let mut positive = false;
            for byte in balance.bytes() {
                match byte {
                    b'0'..=b'9' => { digits += 1; positive |= byte != b'0'; }
                    b'.' => dots += 1,
                    _ => return Some(BlockReason::UsageMissing),
                }
            }
            if digits == 0 || dots > 1 { Some(BlockReason::UsageMissing) }
            else if positive { Some(BlockReason::PurchasedCreditsAvailable) }
            else { None }
        }
        _ => Some(BlockReason::UsageMissing),
    }
}

fn usage_block(usage: &Value, account: &Value, now: i64) -> Option<BlockReason> {
    usage_block_with_review_override(usage, account, now, false)
}

fn usage_block_with_review_override(usage: &Value, account: &Value, now: i64, review_override: bool) -> Option<BlockReason> {
    if !usage.is_object() || !usage["ordinaryUsageAllowed"].is_boolean() {
        return Some(BlockReason::UsageMissing);
    }
    if usage["ordinaryUsageAllowed"] == false { return Some(BlockReason::AllowanceLow); }
    if usage["accountId"].as_str().zip(account["account"]["id"].as_str())
        .is_some_and(|(usage_id, account_id)| usage_id != account_id) {
        return Some(BlockReason::AccountUnavailable);
    }
    let root = &usage["rateLimits"];
    if !root.is_object() { return Some(BlockReason::UsageMissing); }
    if let Some(reason) = credit_block(&root["credits"]) { return Some(reason); }
    let mut snapshots = vec![root];
    if !usage["rateLimitsByLimitId"].is_null() {
        let Some(buckets) = usage["rateLimitsByLimitId"].as_object() else {
            return Some(BlockReason::UsageMissing);
        };
        snapshots.extend(buckets.values());
    }
    let mut windows = 0;
    for snapshot in snapshots {
        if !snapshot.is_object() { return Some(BlockReason::UsageMissing); }
        if !snapshot["credits"].is_null() {
            if let Some(reason) = credit_block(&snapshot["credits"]) { return Some(reason); }
        }
        if snapshot["rateLimitReachedType"].is_string() || snapshot["spendControlReached"] == true {
            return Some(BlockReason::AllowanceLow);
        }
        if review_override && (!snapshot["rateLimitReachedType"].is_null() ||
            !(snapshot["spendControlReached"].is_null() || snapshot["spendControlReached"].is_boolean())) {
            return Some(BlockReason::UsageMissing);
        }
        for key in ["primary", "secondary"] {
            let window = &snapshot[key];
            if window.is_null() { continue; }
            windows += 1;
            let Some(used) = window["usedPercent"].as_f64() else { return Some(BlockReason::UsageMissing) };
            let Some(duration) = window["windowDurationMins"].as_i64() else { return Some(BlockReason::UsageMissing) };
            let Some(reset) = window["resetsAt"].as_i64() else { return Some(BlockReason::UsageMissing) };
            if reset <= now || duration <= 0 { return Some(BlockReason::UsageStale); }
            if !used.is_finite() || !(0.0..=100.0).contains(&used) { return Some(BlockReason::UsageMissing); }
            if used == 100.0 || (!review_override && used > 100.0 - MIN_REMAINING_PERCENT) {
                return Some(BlockReason::AllowanceLow);
            }
        }
    }
    if windows == 0 { Some(BlockReason::UsageMissing) } else { None }
}

fn classify(account: &Value, config: &Value, requirements: &Value) -> (Authentication, Route) {
    let auth = match account["account"]["type"].as_str() {
        Some("chatgpt") => Authentication::Chatgpt,
        Some("apiKey") => Authentication::ApiKey,
        Some(_) => Authentication::Unsupported,
        None if account.get("account").is_some_and(Value::is_null) => Authentication::SignedOut,
        None => Authentication::Unknown,
    };
    let route = if !config.is_object() ||
        !(requirements.is_object() || requirements.is_null()) {
        Route::Unknown
    } else if custom_provider_route(config, requirements) {
        Route::Custom
    } else if auth == Authentication::ApiKey {
        Route::ApiKey
    } else if auth == Authentication::Chatgpt && account["requiresOpenaiAuth"] == true {
        Route::NativeChatgpt
    } else {
        Route::Unknown
    };
    (auth, route)
}

fn custom_provider_route(config: &Value, requirements: &Value) -> bool {
    [config, requirements].into_iter().any(|layer| {
        (!layer["model_provider"].is_null() && layer["model_provider"] != "openai") ||
        (!layer["modelProvider"].is_null() && layer["modelProvider"] != "openai") ||
        !layer["openai_base_url"].is_null() ||
        !layer["openaiBaseUrl"].is_null() ||
        !layer["model_providers"]["openai"].is_null() ||
        !layer["modelProviders"]["openai"].is_null() ||
        ["chatgpt_base_url", "chatgptBaseUrl"].into_iter().any(|key| {
            !layer[key].is_null() &&
                !matches!(layer[key].as_str(), Some(CHATGPT_BASE | "https://chatgpt.com/backend-api"))
        })
    })
}

fn may_load_global_instructions(environment: &[(OsString, OsString)]) -> bool {
    let get = |key: &str| environment.iter().find(|(name, _)| name == key).map(|(_, value)| PathBuf::from(value));
    let home_key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let home = get("CODEX_HOME").or_else(|| get(home_key).map(|path| path.join(".codex")));
    home.is_none_or(|home| ["AGENTS.override.md", "AGENTS.md"].into_iter().any(|name| {
        match fs::metadata(home.join(name)) {
            Ok(metadata) => metadata.is_file() && metadata.len() != 0,
            Err(err) => err.kind() != io::ErrorKind::NotFound,
        }
    }))
}

fn restrictive_settings_verified(config: &Value, requirements: &Value, extra_disabled: &[&str]) -> bool {
    config["approval_policy"] == "never" &&
        config["sandbox_mode"] == "read-only" &&
        config["model_reasoning_effort"] == "low" &&
        config["service_tier"] == "default" &&
        config["web_search"] == "disabled" &&
        config["features"]["skip_host_skill_discovery"] == true &&
        DISABLED_FEATURES.iter().chain(extra_disabled).all(|name| {
            config["features"][name] == false && requirements["featureRequirements"][name] != true
        })
}

fn restrictive_options_verified(status: &Value, requirements: &Value) -> bool {
    let Some(layers) = status["layers"].as_array() else { return false };
    !layers.is_empty() && restrictive_settings_verified(&status["config"], requirements, &[]) &&
        layers.iter().all(|layer| {
            if layer["name"]["type"] == "user" {
                return true; // exec excludes this layer, while the diagnostic RPC can inspect it.
            }
            let Some(layer) = layer["config"].as_object() else { return false };
            !["mcp_servers", "model_instructions_file", "developer_instructions"].iter().any(|&key| {
                layer.get(key).is_some_and(|value| {
                    !(value.is_null() || value.as_object().is_some_and(|table| table.is_empty()))
                })
            })
        })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConversationIdentity {
    pub(crate) harness: String,
    pub(crate) account: [u8; 32],
}

fn conversation_configuration_error() -> crate::AppError {
    error("conversation_provider_configuration", "The effective Codex configuration does not meet Chat's launch requirements.")
}

fn mcp_table(value: &Value) -> Option<Option<&serde_json::Map<String, Value>>> {
    if value.is_null() { Some(None) } else { value.as_object().map(Some) }
}

// The CLI interprets a dotted key path. Only allow a single bare server-name segment.
fn conversation_mcp_overrides(config: &Value) -> Result<Vec<String>> {
    if !config["config"].is_object() { return Err(conversation_configuration_error()); }
    let table = mcp_table(&config["config"]["mcp_servers"]).ok_or_else(conversation_configuration_error)?;
    table.into_iter().flat_map(|table| table.iter()).filter(|(_, entry)| entry["enabled"] != false).map(|(name, _)| {
        if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-') {
            return Err(conversation_configuration_error());
        }
        Ok(format!("mcp_servers.{name}.enabled=false"))
    }).collect()
}

fn conversation_configuration_verified(status: &Value, requirements: &Value, workspace: bool) -> bool {
    let effective = &status["config"];
    let Some(effective_mcp) = mcp_table(&effective["mcp_servers"]) else { return false };
    let disabled = |name: &str| effective_mcp.and_then(|table| table.get(name))
        .is_some_and(|entry| entry["enabled"] == false);
    let Some(layers) = status["layers"].as_array() else { return false };
    !layers.is_empty()
        && (if workspace { workspace_settings_verified(effective, requirements) }
            else { restrictive_settings_verified(effective, requirements, CHAT_DISABLED_FEATURES) })
        && CHAT_INSTRUCTION_KEYS.iter().all(|key| effective[*key].is_null())
        && effective_mcp.is_none_or(|table| table.keys().all(|name| disabled(name)))
        && layers.iter().all(|layer| {
            let config = &layer["config"];
            config.is_object()
                && CHAT_INSTRUCTION_KEYS.iter().all(|key| {
                    config[*key].is_null() || config[*key].as_object().is_some_and(|table| table.is_empty())
                })
                && mcp_table(&config["mcp_servers"]).is_some_and(|table| table.is_none_or(|table| {
                    table.is_empty() || match layer["name"]["type"].as_str() {
                        Some("user") => table.keys().all(|name| disabled(name)),
                        Some("sessionFlags") => table.iter().all(|(name, entry)| {
                            entry == &json!({"enabled":false}) && disabled(name)
                        }),
                        _ => false,
                    }
                }))
        })
}

// The first process only reads configuration. Only the second may open a thread,
// after admission confirms the launch overrides took effect.
#[cfg(test)]
fn chat_app_server_command(mut command: Command) -> Command {
    command.args(["app-server", "--stdio"]);
    restrictive_config(&mut command);
    for name in CHAT_DISABLED_FEATURES {
        command.args(["--disable", name]);
    }
    command
}

fn agent_shell_feature(name: &str) -> bool {
    matches!(name, "shell_tool" | "unified_exec")
}

fn workspace_settings_verified(config: &Value, requirements: &Value) -> bool {
    config["approval_policy"] == "on-request" && config["sandbox_mode"] == "workspace-write" &&
        config["sandbox_workspace_write"]["network_access"] == false &&
        config["sandbox_workspace_write"]["exclude_tmpdir_env_var"] == true &&
        config["sandbox_workspace_write"]["exclude_slash_tmp"] == true &&
        config["sandbox_workspace_write"]["writable_roots"].as_array().is_some_and(Vec::is_empty) &&
        config["model_reasoning_effort"] == "low" && config["service_tier"] == "default" &&
        config["web_search"] == "disabled" && config["features"]["skip_host_skill_discovery"] == true &&
        config["features"]["shell_tool"] == true &&
        DISABLED_FEATURES.iter().chain(CHAT_DISABLED_FEATURES).filter(|name| !agent_shell_feature(name)).all(|name|
            config["features"][name] == false && requirements["featureRequirements"][name] != true)
}

fn workspace_app_server_command(mut launch: Command) -> Command {
    #[cfg(windows)]
    if let Ok(drive) = env::var("SystemDrive") {
        // MXC needs the host drive designator (for example C:), not an absolute path.
        if matches!(drive.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic()) {
            launch.env("SystemDrive", drive);
        }
    }
    launch.args(["app-server", "--stdio"]);
    for config in BASE_CONFIG {
        if cfg!(windows) && config.starts_with("shell_environment_policy.inherit=") {
            // MXC requires SystemRoot in each command's environment. Codex inherits
            // its core variables from the App Server's already filtered environment.
            launch.args(["--config", r#"shell_environment_policy.inherit="core""#]);
            continue;
        }
        if !config.starts_with("approval_policy=") && !config.starts_with("sandbox_mode=") {
            launch.args(["--config", config]);
        }
    }
    for name in DISABLED_FEATURES.iter().chain(CHAT_DISABLED_FEATURES).filter(|name| !agent_shell_feature(name)) {
        launch.args(["--disable", name]);
    }
    launch.args(["--enable", "skip_host_skill_discovery", "--enable", "shell_tool", "--enable", "unified_exec"]);
    if cfg!(windows) { launch.args(["--enable", "prefer_mxc"]); }
    launch.args(["--strict-config",
        "--config", r#"approval_policy="on-request""#,
        "--config", r#"sandbox_mode="workspace-write""#,
        "--config", "sandbox_workspace_write.network_access=false",
        "--config", "sandbox_workspace_write.writable_roots=[]",
        "--config", "sandbox_workspace_write.exclude_tmpdir_env_var=true",
        "--config", "sandbox_workspace_write.exclude_slash_tmp=true",
        "--config", r#"model_provider="openai""#,
        "--config", r#"forced_login_method="chatgpt""#,
        "--config", r#"chatgpt_base_url="https://chatgpt.com/backend-api/""#,
        "--config", "mcp_servers={}"]);
    launch
}

const AGENT_APP_SERVER_VERSION: &str = "0.177.3";

fn agent_chat_launch(project: &Path) -> Result<(AppServer, PathBuf)> {
    let path = trusted_path();
    let binary = locate(&path).ok_or_else(storage_identity_error)?;
    let environment = environment(&path);
    let version = cli_version(command(&binary, &environment, project));
    if version.as_deref() != Some(AGENT_APP_SERVER_VERSION) {
        return Err(error("conversation_app_server_unverified",
            "Agent Chat requires the verified Codex CLI 0.177.3."));
    }
    let launch = || workspace_app_server_command(command(&binary, &environment, project));
    let mut server = AppServer::launch_native(launch()).map_err(|_| conversation_configuration_error())?;
    let config = server.request("config/read", json!({"cwd":crate::shown(project),"includeLayers":false}))
        .map_err(|_| conversation_configuration_error())?;
    let overrides = conversation_mcp_overrides(&config)?;
    if !overrides.is_empty() {
        server.shutdown();
        let mut command = launch();
        for value in overrides { command.args(["--config", &value]); }
        server = AppServer::launch_native(command).map_err(|_| conversation_configuration_error())?;
    }
    Ok((server, binary))
}

pub(crate) fn probe_agent_chat(project: &Path) -> Result<(ConversationIdentity, Vec<ModelChoice>)> {
    let (mut server, binary) = agent_chat_launch(project)?;
    let identity = read_agent_chat_identity(&mut server, &binary, project)?;
    let models = agent_chat_catalog(&mut server)?;
    Ok((identity, models))
}

pub(crate) fn open_agent_chat_app_server(
    model: &str, effort: &str, project: &Path,
) -> Result<(AppServer, ConversationIdentity)> {
    validate_agent_effort(effort)?;
    let (mut server, binary) = agent_chat_launch(project)?;
    let identity = read_agent_chat_identity(&mut server, &binary, project)?;
    verify_agent_chat_model(&mut server, model, effort)?;
    Ok((server, identity))
}

pub(crate) fn verify_agent_chat_app_server(
    server: &mut AppServer, model: &str, effort: &str, project: &Path,
    expected_identity: &ConversationIdentity,
) -> Result<()> {
    validate_agent_effort(effort)?;
    let binary = locate(&trusted_path()).ok_or_else(storage_identity_error)?;
    if read_agent_chat_identity(server, &binary, project)? != *expected_identity {
        return Err(storage_identity_error());
    }
    verify_agent_chat_model(server, model, effort)
}

fn validate_agent_effort(effort: &str) -> Result<()> {
    if !valid_chat_effort(effort) {
        return Err(error("conversation_provider_model", "Choose a supported Chat reasoning effort."));
    }
    Ok(())
}

fn verify_agent_chat_model(server: &mut AppServer, model: &str, effort: &str) -> Result<()> {
    if agent_chat_catalog(server)?.iter().any(|choice|
        choice.model == model && choice.guarded_efforts.iter().any(|supported| supported == effort)) {
        return Ok(());
    }
    Err(error("conversation_provider_model", "Select a model and reasoning effort verified by Codex."))
}

fn agent_chat_catalog(server: &mut AppServer) -> Result<Vec<ModelChoice>> {
    let mut cursor = None;
    let mut catalog = Vec::new();
    for _ in 0..8 {
        let response = server.request("model/list", json!({"cursor":cursor,"limit":100,"includeHidden":false}))
            .map_err(|_| conversation_configuration_error())?;
        let rows = response["data"].as_array().filter(|rows| rows.len() <= 100)
            .ok_or_else(conversation_configuration_error)?;
        catalog.extend(model_choices(rows).into_iter().filter(|model| !model.guarded_efforts.is_empty()));
        if response["nextCursor"].is_null() { return Ok(catalog); }
        let Some(next) = response["nextCursor"].as_str()
            .filter(|next| !next.is_empty() && next.len() <= 1024) else { break };
        if cursor.as_deref() == Some(next) { break }
        cursor = Some(next.to_owned());
    }
    Err(conversation_configuration_error())
}

fn read_agent_chat_identity(
    server: &mut AppServer, binary: &Path, project: &Path,
) -> Result<ConversationIdentity> {
    let (account, auth_store) = read_workspace_chat_account(project, |method, params|
        server.request(method, params).map_err(|_| conversation_configuration_error()))?;
    let account = account_identity(&account, None).ok_or_else(storage_identity_error)?;
    let mut digest = Sha256::new();
    let harness = harness_id(binary, AGENT_APP_SERVER_VERSION, auth_store).ok_or_else(storage_identity_error)?;
    digest.update(harness.as_bytes());
    digest.update([0]);
    let path = trusted_path();
    if let Some((_, home)) = environment(&path).into_iter().find(|(key, _)| key == "CODEX_HOME") {
        digest.update(home.as_encoded_bytes());
    }
    Ok(ConversationIdentity { account, harness: format!("agent-app-server-v2:{:x}", digest.finalize()) })
}

fn read_workspace_chat_account(
    project: &Path, mut read: impl FnMut(&str, Value) -> Result<Value>,
) -> Result<(Value, Option<&'static str>)> {
    let config = read("config/read", json!({"cwd":crate::shown(project),"includeLayers":true}))?;
    let requirements = read("configRequirements/read", json!({}))?;
    let requirements = requirements.get("requirements").ok_or_else(conversation_configuration_error)?;
    let effective = &config["config"];
    if !conversation_configuration_verified(&config, requirements, true) ||
        effective["allow_login_shell"] != false || effective["project_doc_max_bytes"] != 0 ||
        custom_provider_route(effective, requirements) {
        return Err(conversation_configuration_error());
    }
    let account = read("account/read", json!({"refreshToken":false}))?;
    if classify(&account, effective, requirements) != (Authentication::Chatgpt, Route::NativeChatgpt) {
        return Err(error("conversation_native_sign_in",
            "Sign in with ChatGPT using the installed Codex CLI, then check the provider again."));
    }
    if cfg!(windows) && read("windowsSandbox/readiness", json!({}))?["status"] != "ready" {
        return Err(error("conversation_native_sandbox_setup",
            "Codex's Windows workspace sandbox is not ready. Complete any setup offered by the installed Codex CLI, then check the provider again."));
    }
    let store = match effective["cli_auth_credentials_store"].as_str() {
        Some("file") => Some("file"),
        Some("keyring") => Some("keyring"),
        Some("auto") => Some("auto"),
        None if effective["cli_auth_credentials_store"].is_null() => None,
        _ => return Err(storage_identity_error()),
    };
    Ok((account, store))
}

#[cfg(test)]
fn disable_inherited_mcp(launch: impl Fn() -> Command) -> Result<Command> {
    let mut probe = AppServer::launch_native(launch()).map_err(|_| conversation_configuration_error())?;
    let config = probe.request("config/read", json!({"includeLayers":false}))
        .map_err(|_| conversation_configuration_error())?;
    probe.shutdown();
    let mut command = launch();
    for value in conversation_mcp_overrides(&config)? {
        command.args(["--config", &value]);
    }
    Ok(command)
}

fn storage_identity_error() -> crate::AppError {
    error("conversation_provider_identity", "DataForge could not verify the installed Codex binary or ChatGPT account.")
}

#[cfg(test)]
pub(crate) fn admit_conversation(
    harness: &str, selected_model: &str, mut request: impl FnMut(&str, Value) -> Result<Value>,
) -> Result<ConversationIdentity> {
    let config = request("config/read", json!({"includeLayers":true}))?;
    let requirements = request("configRequirements/read", json!({}))?;
    let requirements = requirements.get("requirements")
        .ok_or_else(|| error("conversation_provider_configuration", "Codex did not report its configuration requirements."))?;
    let effective = &config["config"];
    if !conversation_configuration_verified(&config, requirements, false) {
        return Err(conversation_configuration_error());
    }
    let models = request("model/list", json!({"limit":100,"includeHidden":false}))?;
    if !models["data"].as_array().is_some_and(|rows| models["nextCursor"].is_null() &&
        model_choices(rows).iter().any(|choice| choice.model == selected_model && choice.guarded_efforts.iter().any(|effort| effort == "low"))) {
        return Err(error("conversation_provider_model", "Select an available Codex model that supports low reasoning effort."));
    }
    let account = request("account/read", json!({"refreshToken":false}))?;
    if classify(&account, effective, requirements) != (Authentication::Chatgpt, Route::NativeChatgpt) {
        return Err(error("conversation_provider_subscription_route", "Chat requires the native ChatGPT subscription route."));
    }
    let usage = request("account/rateLimits/read", json!({}))?;
    #[cfg(test)]
    if std::env::var_os("DATAFORGE_CHAT_LIVE_TURN").is_some() {
        println!("admission allowance: {}", serde_json::to_value(usage_windows(&usage)).unwrap());
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH)
        .map_err(|_| error("conversation_provider_clock", "System clock is unavailable."))?.as_secs() as i64;
    if let Some(reason) = usage_block(&usage, &account, now) {
        return Err(error(reason.code(), "Codex subscription usage checks blocked this turn."));
    }
    let account = account_identity(&account, Some(&usage)).ok_or_else(storage_identity_error)?;
    let store = &effective["cli_auth_credentials_store"];
    let store = match store.as_str() {
        Some(store @ ("file" | "keyring" | "auto")) => store,
        None if store.is_null() => "default",
        _ => return Err(storage_identity_error()),
    };
    Ok(ConversationIdentity { harness: format!("{harness}:{store}"), account })
}

fn harness_id(binary: &Path, version: &str, auth_store: Option<&str>) -> Option<String> {
    let metadata = fs::metadata(binary).ok()?;
    if metadata.len() > MAX_BINARY_BYTES {
        return None;
    }
    let hash = crate::hash_file(binary).ok()?;
    let mut id = Sha256::new();
    id.update(b"codex-exec/native-chatgpt/v1\0");
    id.update(binary.as_os_str().as_encoded_bytes());
    id.update(b"\0");
    id.update(version.as_bytes());
    id.update(b"\0");
    id.update(hash.as_bytes());
    id.update(b"\0");
    id.update(auth_store.unwrap_or_default().as_bytes());
    Some(format!("{:x}", id.finalize()))
}

pub(super) fn probe() -> Result<Diagnostic> {
    probe_for_review(false)
}

pub(super) fn probe_for_review(review_override_enabled: bool) -> Result<Diagnostic> {
    let path = trusted_path();
    let environment = environment(&path);
    let executable = locate(&path);
    let mut diagnostic = Diagnostic {
        installed: executable.is_some(),
        version: None,
        authentication: Authentication::Unknown,
        route: Route::Unknown,
        restrictive_options_verified: false,
        global_instructions_present: false,
        usage_safeguards_passed: false,
        blocking_reasons: Vec::new(),
        audit_blocking_reasons: Vec::new(),
        review_override_enabled,
        usage_windows: Vec::new(),
        models: Vec::new(),
        catalog_status: CatalogStatus::Unavailable,
        harness_id: None,
        account_identity: None,
        executable,
        auth_store: None,
        environment,
    };
    let Some(binary) = diagnostic.executable.as_deref() else {
        diagnostic.add_blocker(BlockReason::CliUnavailable);
        return Ok(diagnostic);
    };
    let scratch = ProbeDirectory::create()?;
    let command_here = || command(binary, &diagnostic.environment, &scratch.0);
    // These read-only queries use independent processes. Neither result is
    // admissible unless both succeeded under the restrictive launch profile.
    let (version, status) = std::thread::scope(|scope| {
        let status = scope.spawn(|| app_server_status(command_here()));
        (cli_version(command_here()), status.join().ok().flatten())
    });
    diagnostic.version = version;
    if let Some(version) = diagnostic.version.as_deref() {
        if let Some((account, config, requirements, usage, models)) = status {
            let Some(requirements) = requirements.get("requirements") else {
                diagnostic.add_blocker(BlockReason::ConfigurationUnsupported);
                return Ok(diagnostic);
            };
            (diagnostic.authentication, diagnostic.route) = classify(&account, &config["config"], requirements);
            diagnostic.account_identity = account_identity(&account, usage.as_ref());
            diagnostic.restrictive_options_verified = restrictive_options_verified(&config, requirements);
            diagnostic.global_instructions_present = may_load_global_instructions(&diagnostic.environment);
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| error("audit_provider_clock", "System clock is unavailable."))?.as_secs() as i64;
            let reported_usage = usage.as_ref().unwrap_or(&Value::Null);
            let strict_block = usage_block(reported_usage, &account, now);
            let audit_block = if review_override_enabled {
                usage_block_with_review_override(reported_usage, &account, now, true)
            } else { strict_block };
            diagnostic.usage_safeguards_passed = strict_block.is_none();
            diagnostic.blocking_reasons.extend(strict_block);
            diagnostic.audit_blocking_reasons.extend(audit_block);
            if let Some(usage) = usage.as_ref() { diagnostic.usage_windows = usage_windows(usage); }
            if let Some(models) = models {
                diagnostic.models = models;
                diagnostic.catalog_status = CatalogStatus::Reported;
            }
            let auth_store = &config["config"]["cli_auth_credentials_store"];
            diagnostic.auth_store = match auth_store.as_str() {
                Some("file") => Some("file"),
                Some("keyring") => Some("keyring"),
                Some("auto") => Some("auto"),
                _ => None,
            };
            if !auth_store.is_null() && diagnostic.auth_store.is_none() {
                diagnostic.restrictive_options_verified = false;
            }
            if diagnostic.route == Route::NativeChatgpt && diagnostic.restrictive_options_verified &&
                !diagnostic.global_instructions_present {
                diagnostic.harness_id = harness_id(binary, version, diagnostic.auth_store);
            }
        }
    }
    if diagnostic.version.is_none() || diagnostic.authentication == Authentication::Unknown {
        diagnostic.add_blocker(BlockReason::AccountUnavailable);
    } else if diagnostic.authentication != Authentication::Chatgpt {
        diagnostic.add_blocker(BlockReason::AuthenticationRequired);
    }
    if diagnostic.route != Route::NativeChatgpt {
        diagnostic.add_blocker(BlockReason::SubscriptionRouteRequired);
    }
    if !diagnostic.restrictive_options_verified || diagnostic.global_instructions_present {
        diagnostic.add_blocker(BlockReason::ConfigurationUnsupported);
    }
    Ok(diagnostic)
}

pub(super) fn review_command(diagnostic: &Diagnostic, selected_model: &str, scratch: &Path, schema: &Path) -> Result<Command> {
    let mut command = guarded_exec_command(diagnostic, selected_model, "low", scratch)?;
    command.arg("--output-schema").arg(schema).arg("-");
    Ok(command)
}

pub(crate) fn chat_admission(diagnostic: &Diagnostic, model: &str, effort: &str) -> Result<ConversationIdentity> {
    if let Some(reason) = diagnostic.admission_block() {
        return Err(error(reason.code(), "Codex subscription or configuration checks blocked this turn."));
    }
    if !diagnostic.catalog_reported() {
        return Err(error(BlockReason::ModelCatalogUnavailable.code(), "Codex did not report a verified model catalog."));
    }
    if !diagnostic.models.iter().any(|choice|
        choice.model == model && choice.guarded_efforts.iter().any(|value| value == effort)) {
        return Err(error("conversation_provider_model", "Select a verified Codex model and reasoning effort."));
    }
    Ok(ConversationIdentity {
        harness: diagnostic.harness_id().ok_or_else(storage_identity_error)?.into(),
        account: diagnostic.account_identity().ok_or_else(storage_identity_error)?,
    })
}

pub(crate) fn chat_command(diagnostic: &Diagnostic, selected_model: &str, effort: &str, scratch: &Path) -> Result<Command> {
    chat_admission(diagnostic, selected_model, effort)?;
    let mut command = guarded_exec_command(diagnostic, selected_model, effort, scratch)?;
    command.arg("-");
    Ok(command)
}

pub(crate) fn supports_chat_reasoning_summary(diagnostic: &Diagnostic) -> bool {
    // Reviewed release: exec projects only the app-server `summary` field into JSONL reasoning.text.
    diagnostic.version.as_deref() == Some("0.172.0")
}

fn guarded_exec_command(diagnostic: &Diagnostic, selected_model: &str, effort: &str, scratch: &Path) -> Result<Command> {
    if may_load_global_instructions(&diagnostic.environment) {
        return Err(error("audit_provider_configuration", "Codex can load global instructions outside the approved audit package."));
    }
    let executable = diagnostic.executable.as_deref()
        .filter(|_| diagnostic.harness_id().is_some() && diagnostic.route == Route::NativeChatgpt &&
            diagnostic.restrictive_options_verified)
        .ok_or_else(|| error("audit_provider_route", "The installed Codex CLI needs a verified native ChatGPT route and compatible permissions."))?;
    let mut command = command(executable, &diagnostic.environment, scratch);
    command.args(["exec", "--ignore-user-config", "--ignore-rules", "--ephemeral",
        "--skip-git-repo-check", "--json", "--sandbox", "read-only", "--strict-config"]);
    restrictive_config_with_effort(&mut command, effort);
    command.args(["--config", r#"model_provider="openai""#,
        "--config", r#"forced_login_method="chatgpt""#,
        "--config", &format!("chatgpt_base_url=\"{CHATGPT_BASE}\""),
        "--config", "hide_agent_reasoning=true"]);
    if let Some(store) = diagnostic.auth_store {
        command.args(["--config", &format!("cli_auth_credentials_store=\"{store}\"")]);
    }
    command.arg("--model").arg(selected_model).arg("-C").arg(scratch);
    Ok(command)
}

#[cfg(test)]
pub(crate) fn synthetic_diagnostic(account: Option<&str>, harness: &str, model: &str, blocked: Option<BlockReason>) -> Diagnostic {
    Diagnostic {
        installed: true, version: Some("0.172.0".into()), authentication: Authentication::Chatgpt,
        route: Route::NativeChatgpt, restrictive_options_verified: true, global_instructions_present: false,
        usage_safeguards_passed: blocked.is_none(),
        blocking_reasons: blocked.into_iter().collect(), audit_blocking_reasons: blocked.into_iter().collect(),
        review_override_enabled: false, usage_windows: vec![],
        models: model_choices(&[json!({"model":model,"displayName":"Synthetic model","hidden":false,
            "isDefault":true,"defaultReasoningEffort":"low","supportedReasoningEfforts":[{"reasoningEffort":"low"}]})]),
        catalog_status: CatalogStatus::Reported,
        harness_id: Some(harness.into()),
        account_identity: account.and_then(|email| account_identity(&json!({"account":{"type":"chatgpt","email":email}}), None)),
        executable: None, auth_store: None, environment: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace_profile() -> Value {
        let features: serde_json::Map<String, Value> = DISABLED_FEATURES.iter()
            .chain(CHAT_DISABLED_FEATURES).map(|feature| ((*feature).into(), Value::Bool(agent_shell_feature(feature))))
            .chain([("skip_host_skill_discovery".into(), Value::Bool(true))]).collect();
        json!({"config":{
            "features":features,
            "approval_policy":"on-request","sandbox_mode":"workspace-write","model_reasoning_effort":"low",
            "sandbox_workspace_write":{"network_access":false,"writable_roots":[],
                "exclude_tmpdir_env_var":true,"exclude_slash_tmp":true},
            "service_tier":"default","web_search":"disabled","allow_login_shell":false,
            "project_doc_max_bytes":0,"mcp_servers":{"inherited":{"enabled":false}}
        },"layers":[{"name":{"type":"user"},"config":{"mcp_servers":{"inherited":{"enabled":true}}}}]})
    }

    #[test]
    fn conversation_native_effort_still_requires_single_turn_policy() {
        assert!(validate_agent_effort("high").is_ok());
        for invalid in ["ultra", "persistent", "", "high\n"] {
            assert!(validate_agent_effort(invalid).is_err());
        }
    }

    #[test]
    fn conversation_workspace_profile_requires_native_approvals_and_disables_extra_access() {
        let config = workspace_profile();
        assert!(conversation_configuration_verified(&config, &Value::Null, true));
        for (field, value) in [
            ("approval_policy", json!("never")),
            ("sandbox_mode", json!("danger-full-access")),
            ("sandbox_workspace_write", json!({"network_access":true})),
            ("sandbox_workspace_write", json!({"network_access":false,"writable_roots":["other"]})),
            ("developer_instructions", json!("fixture instructions")),
            ("mcp_servers", json!({"inherited":{"enabled":true}})),
        ] {
            let mut unsafe_config = config.clone();
            unsafe_config["config"][field] = value;
            assert!(!conversation_configuration_verified(&unsafe_config, &Value::Null, true));
        }
        assert!(!conversation_configuration_verified(&config, &json!({"featureRequirements":{"goals":true}}), true));
    }

    #[test]
    fn conversation_workspace_uses_codex_managed_account_metadata_without_a_billing_probe() {
        let project = Path::new("fixture-project");
        let mut requests = Vec::new();
        let (account, _) = read_workspace_chat_account(project, |method, params| {
            requests.push(method.to_owned());
            match method {
                "config/read" => {
                    assert_eq!(params["cwd"], "fixture-project");
                    Ok(workspace_profile())
                }
                "configRequirements/read" => Ok(json!({"requirements":null})),
                "account/read" => {
                    assert_eq!(params, json!({"refreshToken":false}));
                    Ok(json!({"account":{"type":"chatgpt","email":"fixture@example.invalid"},"requiresOpenaiAuth":true}))
                }
                "windowsSandbox/readiness" => Ok(json!({"status":"ready"})),
                _ => panic!("unexpected provider request: {method}"),
            }
        }).unwrap();
        assert!(account_identity(&account, None).is_some());
        let mut expected = vec!["config/read", "configRequirements/read", "account/read"];
        if cfg!(windows) { expected.push("windowsSandbox/readiness"); }
        assert_eq!(requests, expected);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "installed Codex Windows sandbox command against a synthetic CSV, no inference"]
    fn chat_workspace_command_reads_csv_with_host_system_drive() {
        let path = trusted_path();
        let binary = locate(&path).unwrap();
        let fixture = ProbeDirectory::create().unwrap();
        let project = ProbeDirectory::create().unwrap();
        let csv = "region,revenue\nwest,5\n";
        fs::write(project.0.join("fixture.csv"), csv).unwrap();
        let mut vars = environment(&path);
        vars.retain(|(name, _)| name != "CODEX_HOME");
        vars.push(("CODEX_HOME".into(), fixture.0.as_os_str().into()));
        let cmd = PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32").join("cmd.exe");
        let launch = || workspace_app_server_command(command(&binary, &vars, &project.0));
        let run = |launch| {
            let mut server = AppServer::launch_native(launch).unwrap();
            server.request("command/exec", json!({
                "command": [cmd, "/D", "/C", "type", "fixture.csv"],
                "cwd": crate::shown(&project.0),
                "sandboxPolicy": {"type": "workspaceWrite", "networkAccess": false},
                "timeoutMs": 5000
            }))
        };
        let mut without_drive = launch();
        without_drive.env_remove("SystemDrive");
        assert!(run(without_drive).is_err(), "MXC accepted a missing host SystemDrive");
        let mut without_core = launch();
        without_core.args(["--config", r#"shell_environment_policy.inherit="none""#]);
        let rejected = run(without_core).unwrap();
        assert_ne!(rejected["exitCode"], 0);
        assert!(rejected["stderr"].as_str().is_some_and(|text| text.contains("SYSTEMROOT")));
        let result = run(launch()).unwrap();
        assert_eq!(result["exitCode"], 0, "synthetic command failed: {}", result["stderr"]);
        assert_eq!(result["stdout"], csv);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "installed Codex MCP startup canary; isolated synthetic config, no inference"]
    fn chat_mcp_launch_keeps_inherited_server_disabled() {
        let path = trusted_path();
        let binary = locate(&path).unwrap();
        let node = path.iter().map(|dir| dir.join("node.exe")).find(|file| file.is_file()).unwrap();
        let fixture = ProbeDirectory::create().unwrap();
        let scratch = ProbeDirectory::create().unwrap();
        let marker = fixture.0.join("external-mcp-started");
        let marker_literal = serde_json::to_string(marker.to_str().unwrap()).unwrap();
        let script = format!("require('node:fs').writeFileSync({marker_literal}, 'started')");
        assert!(command(&node, &environment(&path), &scratch.0).args(["-e", &script]).status().unwrap().success());
        assert!(marker.is_file());
        fs::remove_file(&marker).unwrap();
        let node = serde_json::to_string(node.to_str().unwrap()).unwrap();
        let script = serde_json::to_string(&script).unwrap();
        let config_text = format!(
            "[mcp_servers.dataforge-canary]\ncommand = {node}\nargs = ['-e', {script}]\n"
        );
        let fixture_config = fixture.0.join("config.toml");
        fs::write(&fixture_config, &config_text).unwrap();
        let mut environment = environment(&path);
        environment.retain(|(name, _)| name != "CODEX_HOME");
        environment.push(("CODEX_HOME".into(), fixture.0.as_os_str().into()));
        let launch = || workspace_app_server_command(command(&binary, &environment, &scratch.0));
        assert_eq!(cli_version(command(&binary, &environment, &scratch.0)).as_deref(), Some(AGENT_APP_SERVER_VERSION));
        let command = disable_inherited_mcp(launch).unwrap();
        assert!(command.get_args().any(|arg| arg == "mcp_servers.dataforge-canary.enabled=false"));
        assert!(!marker.exists(), "configuration discovery spawned the MCP canary");
        let mut server = AppServer::launch_native(command).unwrap();
        let config = server.request("config/read", json!({"includeLayers":true})).unwrap();
        let requirements = server.request("configRequirements/read", json!({})).unwrap();
        assert!(conversation_configuration_verified(&config, &requirements["requirements"], true));
        assert_eq!(config["config"]["mcp_servers"]["dataforge-canary"]["enabled"], false);
        let thread = server.agent_thread("gpt-6.2-sol", "low", None).unwrap();
        let runtime = server.request("mcpServerStatus/list", json!({
            "threadId":thread.id, "limit":100, "detail":"toolsAndAuthOnly"
        })).unwrap();
        assert!(runtime["data"].as_array().is_some_and(|rows| rows.len() == 1
            && rows[0]["runtimeStatus"] == "disabled"));
        server.shutdown();
        assert!(!marker.exists(), "the guarded thread spawned the MCP canary");
        assert_eq!(fs::read_to_string(fixture_config).unwrap(), config_text);
    }

    #[test]
    fn advisory_consent_account_identity_stays_private_and_tracks_the_workspace() {
        let first = json!({"account":{"type":"chatgpt","email":"fixture@example.invalid","workspaceName":"One"}});
        let second = json!({"account":{"type":"chatgpt","email":"fixture@example.invalid","workspaceName":"Two"}});
        assert!(account_identity(&first, None).is_some());
        assert_ne!(account_identity(&first, None), account_identity(&second, None));
        let no_identity = json!({"account":{"type":"chatgpt","email":null,"workspaceName":"One"}});
        assert!(account_identity(&no_identity, None).is_none());
        assert!(account_identity(&no_identity, Some(&json!({"accountId":"synthetic-id"}))).is_some());
        let value = serde_json::to_value(synthetic_diagnostic(Some("fixture@example.invalid"), "harness", "mock", None)).unwrap();
        assert!(value.get("account_identity").is_none());
        assert!(!value.to_string().contains("fixture@example.invalid"));
    }

    fn healthy_usage() -> Value {
        json!({"ordinaryUsageAllowed":true, "accountId":"account-1", "rateLimits":{
            "limitId":"codex", "primary":{"usedPercent":20,"windowDurationMins":300,"resetsAt":2000},
            "secondary":{"usedPercent":50,"windowDurationMins":10080,"resetsAt":3000},
            "credits":{"hasCredits":false,"unlimited":false,"balance":"0"}
        }})
    }

    #[test]
    fn conversation_admission_rechecks_effective_layers_route_account_and_credits() {
        let mut effective = json!({
            "approval_policy":"never", "sandbox_mode":"read-only", "model_reasoning_effort":"low",
            "service_tier":"default", "web_search":"disabled", "features":{"skip_host_skill_discovery":true}
        });
        for name in DISABLED_FEATURES.iter().chain(CHAT_DISABLED_FEATURES) {
            effective["features"][*name] = json!(false);
        }
        let config = json!({"config":effective,"layers":[{"name":{"type":"user"},"config":{}}]});
        let account = json!({"account":{"type":"chatgpt","id":"account-1"},"requiresOpenaiAuth":true});
        let mut usage = healthy_usage();
        let future = (SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64) + 3600;
        usage["rateLimits"]["primary"]["resetsAt"] = json!(future);
        usage["rateLimits"]["secondary"]["resetsAt"] = json!(future);
        let admit = |config: &Value, account: &Value, usage: &Value| {
            admit_conversation("fixture", "synthetic", |method, _| Ok(match method {
                "config/read" => config.clone(),
                "configRequirements/read" => json!({"requirements":null}),
                "model/list" => json!({"nextCursor":null,"data":[{"model":"synthetic","hidden":false,
                    "displayName":"Synthetic","supportedReasoningEfforts":[{"reasoningEffort":"low"}]}]}),
                "account/read" => account.clone(),
                "account/rateLimits/read" => usage.clone(),
                _ => panic!("unexpected provider request"),
            }))
        };
        let initial = admit(&config, &account, &usage).unwrap();
        let mut altered = config.clone();
        altered["layers"][0]["config"]["mcp_servers"] = json!({"unknown":{"command":"synthetic"}});
        assert_eq!(admit(&altered, &account, &usage).unwrap_err().code, "conversation_provider_configuration");
        assert_eq!(conversation_mcp_overrides(&json!({"config":{"mcp_servers":{
            "local-1":{"command":"fixture"},"remote_2":{"enabled":false}
        }}})).unwrap(), ["mcp_servers.local-1.enabled=false"]);
        assert!(conversation_mcp_overrides(&json!({"config":{"mcp_servers":{"unsafe.key":{}}}})).is_err());
        altered["config"]["mcp_servers"] = json!({"unknown":{"command":"synthetic","enabled":false}});
        altered["layers"].as_array_mut().unwrap().push(json!({
            "name":{"type":"sessionFlags"}, "config":{"mcp_servers":{"unknown":{"enabled":false}}}
        }));
        assert_eq!(admit(&altered, &account, &usage).unwrap(), initial);
        for enabled in [json!(true), json!(null), json!("false")] {
            altered["config"]["mcp_servers"]["unknown"]["enabled"] = enabled;
            assert_eq!(admit(&altered, &account, &usage).unwrap_err().code, "conversation_provider_configuration");
        }
        altered["config"]["mcp_servers"]["unknown"]["enabled"] = json!(false);
        altered["layers"][0]["name"]["type"] = json!("system");
        assert_eq!(admit(&altered, &account, &usage).unwrap_err().code, "conversation_provider_configuration");
        altered = config.clone();
        altered["config"]["chatgpt_base_url"] = json!("https://example.invalid/");
        assert_eq!(admit(&altered, &account, &usage).unwrap_err().code, "conversation_provider_subscription_route");
        let mut other = account.clone();
        other["account"]["id"] = json!("account-2");
        assert!(admit(&config, &other, &usage).is_err());
        usage["accountId"] = json!("account-2");
        assert_ne!(admit(&config, &other, &usage).unwrap(), initial);
        usage["rateLimits"]["credits"]["balance"] = Value::Null;
        assert!(admit(&config, &other, &usage).is_ok());
        usage["rateLimits"]["credits"]["hasCredits"] = json!(true);
        assert_eq!(admit(&config, &other, &usage).unwrap_err().code, "audit_provider_purchased_credits_available");
        usage["rateLimits"]["credits"]["hasCredits"] = json!(false);
        usage["rateLimits"]["credits"]["balance"] = json!("5");
        assert_eq!(admit(&config, &other, &usage).unwrap_err().code, "audit_provider_purchased_credits_available");
    }

    #[test]
    fn usage_requires_every_fresh_window_and_no_purchased_credits() {
        let account = json!({"account":{"id":"account-1","type":"chatgpt"}});
        let healthy = healthy_usage();
        assert_eq!(usage_block(&healthy, &account, 1000), None);
        let mut usage = healthy.clone();
        usage["rateLimits"]["secondary"]["usedPercent"] = json!(85);
        assert_eq!(usage_block(&usage, &account, 1000), None);
        usage["rateLimits"]["secondary"]["usedPercent"] = json!(86);
        assert_eq!(usage_block(&usage, &account, 1000), Some(BlockReason::AllowanceLow));
        usage = healthy.clone();
        usage["rateLimitsByLimitId"] = json!({"model":{
            "primary":{"usedPercent":100,"windowDurationMins":300,"resetsAt":2000}}});
        assert_eq!(usage_block(&usage, &account, 1000), Some(BlockReason::AllowanceLow));
        usage = healthy.clone();
        usage["rateLimits"]["credits"]["balance"] = json!("1.5");
        assert_eq!(usage_block(&usage, &account, 1000), Some(BlockReason::PurchasedCreditsAvailable));
        usage["rateLimits"]["credits"]["balance"] = json!("0");
        usage["rateLimits"]["credits"]["hasCredits"] = json!(true);
        assert_eq!(usage_block(&usage, &account, 1000), Some(BlockReason::PurchasedCreditsAvailable));
    }

    #[test]
    fn audit_override_only_skips_the_local_allowance_buffer() {
        let account = json!({"account":{"id":"account-1","type":"chatgpt"}});
        let mut low = healthy_usage();
        low["rateLimits"]["primary"]["usedPercent"] = json!(90);
        assert_eq!(usage_block(&low, &account, 1000), Some(BlockReason::AllowanceLow));
        assert_eq!(usage_block_with_review_override(&low, &account, 1000, true), None);

        let mut denied = low.clone();
        denied["ordinaryUsageAllowed"] = json!(false);
        let mut exhausted = low.clone();
        exhausted["rateLimits"]["secondary"]["usedPercent"] = json!(100);
        let mut spend_limited = low.clone();
        spend_limited["rateLimits"]["spendControlReached"] = json!(true);
        let mut rate_limited = low.clone();
        rate_limited["rateLimits"]["rateLimitReachedType"] = json!("rate_limit_reached");
        let mut credited = low.clone();
        credited["rateLimitsByLimitId"] = json!({"another":{"credits":{
            "hasCredits":true,"unlimited":false,"balance":"1.0"}}});
        let mut expired = low.clone();
        expired["rateLimits"]["secondary"]["resetsAt"] = json!(1000);
        let mut malformed = low.clone();
        malformed["rateLimits"]["spendControlReached"] = json!("false");
        let mut wrong_account = low;
        wrong_account["accountId"] = json!("other-account");
        for (usage, reason) in [
            (denied, BlockReason::AllowanceLow),
            (exhausted, BlockReason::AllowanceLow),
            (spend_limited, BlockReason::AllowanceLow),
            (rate_limited, BlockReason::AllowanceLow),
            (credited, BlockReason::PurchasedCreditsAvailable),
            (expired, BlockReason::UsageStale),
            (malformed, BlockReason::UsageMissing),
            (wrong_account, BlockReason::AccountUnavailable),
        ] {
            assert_eq!(usage_block_with_review_override(&usage, &account, 1000, true), Some(reason));
        }
    }

    #[test]
    fn usage_handles_documented_nullable_credit_balance_without_weakening_admission() {
        let account = json!({"account":{"id":"account-1","type":"chatgpt"}});
        for (balance, expected) in [
            (json!("0"), None),
            (json!("0.00"), None),
            (Value::Null, None),
            (json!("1.5"), Some(BlockReason::PurchasedCreditsAvailable)),
            (json!(""), Some(BlockReason::UsageMissing)),
            (json!("invalid"), Some(BlockReason::UsageMissing)),
            (json!("-1"), Some(BlockReason::UsageMissing)),
            (json!(0), Some(BlockReason::UsageMissing)),
            (json!(false), Some(BlockReason::UsageMissing)),
            (json!([]), Some(BlockReason::UsageMissing)),
            (json!({}), Some(BlockReason::UsageMissing)),
        ] {
            let mut usage = healthy_usage();
            usage["rateLimits"]["credits"]["balance"] = balance;
            assert_eq!(usage_block(&usage, &account, 1000), expected, "balance: {}", usage["rateLimits"]["credits"]["balance"]);
        }
        let mut usage = healthy_usage();
        usage["rateLimits"]["credits"].as_object_mut().unwrap().remove("balance");
        assert_eq!(usage_block(&usage, &account, 1000), Some(BlockReason::UsageMissing));
        for (flag, expected) in [
            ("hasCredits", BlockReason::PurchasedCreditsAvailable),
            ("unlimited", BlockReason::PurchasedCreditsAvailable),
        ] {
            let mut usage = healthy_usage();
            usage["rateLimits"]["credits"]["balance"] = Value::Null;
            usage["rateLimits"]["credits"][flag] = json!(true);
            assert_eq!(usage_block(&usage, &account, 1000), Some(expected));
        }
        let mut usage = healthy_usage();
        usage["rateLimitsByLimitId"] = json!({"other":{"credits":{
            "hasCredits":false,"unlimited":false,"balance":null}}});
        assert_eq!(usage_block(&usage, &account, 1000), None);
        usage["rateLimitsByLimitId"]["other"]["credits"]["hasCredits"] = json!(true);
        assert_eq!(usage_block(&usage, &account, 1000), Some(BlockReason::PurchasedCreditsAvailable));
    }

    #[test]
    fn usage_rejects_missing_stale_and_wrong_account_metadata() {
        let account = json!({"account":{"id":"account-1","type":"chatgpt"}});
        let mut usage = healthy_usage();
        usage["rateLimits"]["primary"]["resetsAt"] = json!(1000);
        assert_eq!(usage_block(&usage, &account, 1000), Some(BlockReason::UsageStale));
        usage = healthy_usage();
        usage["rateLimits"]["primary"]["usedPercent"] = Value::Null;
        assert_eq!(usage_block(&usage, &account, 1000), Some(BlockReason::UsageMissing));
        usage = healthy_usage();
        usage["rateLimits"]["credits"] = Value::Null;
        assert_eq!(usage_block(&usage, &account, 1000), Some(BlockReason::UsageMissing));
        usage = healthy_usage();
        usage["ordinaryUsageAllowed"] = Value::Null;
        assert_eq!(usage_block(&usage, &account, 1000), Some(BlockReason::UsageMissing));
        usage = healthy_usage();
        usage["accountId"] = json!("other-account");
        assert_eq!(usage_block(&usage, &account, 1000), Some(BlockReason::AccountUnavailable));
    }

    #[test]
    fn model_catalog_keeps_visible_order_and_provider_defaults() {
        let response = json!({"data":[
            {"id":"catalog-model", "model":"codex-low", "displayName":"Codex Low", "hidden":false,
                "supportedReasoningEfforts":[{"reasoningEffort":"max"},{"reasoningEffort":"low"}],
                "defaultReasoningEffort":"max", "isDefault":true},
            {"model":"hidden", "displayName":"Hidden", "hidden":true,
                "supportedReasoningEfforts":[{"reasoningEffort":"low"}]},
            {"model":"high", "displayName":"High only", "hidden":false,
                "supportedReasoningEfforts":[{"reasoningEffort":"high"}]}
        ], "nextCursor":null});
        let choices = model_choices(response["data"].as_array().unwrap());
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0].id, "catalog-model");
        assert_eq!(choices[0].model, "codex-low");
        assert_eq!(choices[0].supported_efforts, ["max", "low"]);
        assert_eq!(choices[0].default_effort.as_deref(), Some("max"));
        assert!(choices[0].is_default);
        assert_eq!(choices[1].model, "high");
        let rows = b"{\"id\":6,\"result\":{\"data\":[],\"nextCursor\":\"page-two\"}}\n{\"id\":7,\"result\":{\"data\":[]}}\n";
        let mut requests = Vec::new();
        assert!(read_model_catalog(&mut requests, &mut rows.as_slice()).unwrap().is_empty());
        assert!(String::from_utf8(requests).unwrap().contains(r#""cursor":"page-two""#));
        let partial = &rows[..rows.iter().position(|byte| *byte == b'\n').unwrap()+1];
        assert!(read_model_catalog(&mut Vec::new(), &mut &*partial).is_err());
    }

    #[test]
    fn chat_requires_a_reported_pair_and_sets_exactly_one_effort_argument() {
        let scratch = ProbeDirectory::create().unwrap();
        let mut diagnostic = synthetic_diagnostic(Some("fixture@example.test"), "harness", "other", None);
        diagnostic.executable = Some(PathBuf::from("codex.exe"));
        diagnostic.environment.push(("CODEX_HOME".into(), scratch.0.as_os_str().into()));
        diagnostic.models = model_choices(&[json!({
            "model":"reasoner", "displayName":"Reasoner", "hidden":false,
            "supportedReasoningEfforts":[{"reasoningEffort":"max"},{"reasoningEffort":"ultra"},{"reasoningEffort":"persistent"}]
        })]);
        assert_eq!(diagnostic.models[0].supported_efforts, ["max", "ultra", "persistent"]);
        assert_eq!(diagnostic.models[0].guarded_efforts, ["max"]);
        assert!(!diagnostic.supports_model("reasoner"));
        for (model, effort) in [("reasoner","low"), ("reasoner","ultra"), ("reasoner","persistent"), ("other","max")] {
            assert_eq!(chat_command(&diagnostic, model, effort, &scratch.0).unwrap_err().code, "conversation_provider_model");
        }
        let command = chat_command(&diagnostic, "reasoner", "max", &scratch.0).unwrap();
        let args: Vec<_> = command.get_args().map(|arg| arg.to_string_lossy()).collect();
        assert!(args.windows(2).any(|pair| pair == ["--model","reasoner"]));
        assert_eq!(args.iter().filter(|arg| arg.starts_with("model_reasoning_effort=")).map(|arg| arg.as_ref()).collect::<Vec<_>>(),
            [r#"model_reasoning_effort="max""#]);
        assert!(args.contains(&r#"approval_policy="never""#.into()));
        for blocked in [BlockReason::SubscriptionRouteRequired, BlockReason::AllowanceLow,
            BlockReason::PurchasedCreditsAvailable, BlockReason::UsageMissing] {
            diagnostic.blocking_reasons = vec![blocked];
            assert_eq!(chat_admission(&diagnostic, "reasoner", "max").unwrap_err().code, blocked.code());
        }
        diagnostic.blocking_reasons.clear();
        diagnostic.catalog_status = CatalogStatus::Unavailable;
        assert_eq!(chat_admission(&diagnostic, "reasoner", "max").unwrap_err().code, BlockReason::ModelCatalogUnavailable.code());
    }

    #[test]
    fn selected_model_is_passed_to_the_restricted_exec_command() {
        let scratch = ProbeDirectory::create().unwrap();
        let diagnostic = Diagnostic {
            installed: true, version: Some("0.172.0".into()), authentication: Authentication::Chatgpt,
            route: Route::NativeChatgpt, restrictive_options_verified: true,
            global_instructions_present: false, usage_safeguards_passed: true,
            blocking_reasons: vec![], audit_blocking_reasons: vec![], review_override_enabled: false, usage_windows: vec![],
            models: synthetic_diagnostic(None, "harness", "codex-low", None).models,
            catalog_status: CatalogStatus::Reported,
            harness_id: Some("synthetic-harness".into()), account_identity: None, executable: Some(PathBuf::from("codex.exe")),
            auth_store: None, environment: vec![("CODEX_HOME".into(), scratch.0.as_os_str().into())],
        };
        assert!(diagnostic.supports_model("codex-low"));
        assert!(!diagnostic.supports_model("other"));
        assert!(supports_chat_reasoning_summary(&diagnostic));
        let command = review_command(&diagnostic, "codex-low", &scratch.0, &scratch.0.join("schema.json")).unwrap();
        let args: Vec<_> = command.get_args().map(|arg| arg.to_string_lossy().into_owned()).collect();
        assert!(args.windows(2).any(|pair| pair == ["--model", "codex-low"]));
        assert!(args.iter().any(|arg| arg == "service_tier=\"default\""));
        assert!(args.iter().any(|arg| arg == "model_reasoning_effort=\"low\""));
        for version in [None, Some("0.171.0"), Some("0.172.0-alpha.1"), Some("0.172.1")] {
            let mut diagnostic = synthetic_diagnostic(None, "synthetic-harness", "codex-low", None);
            diagnostic.version = version.map(str::to_owned);
            assert!(!supports_chat_reasoning_summary(&diagnostic));
        }
    }

    #[test]
    fn codex_probe_classifies_only_native_chatgpt_as_admissible() {
        let chatgpt = json!({"account":{"type":"chatgpt"},"requiresOpenaiAuth":true});
        let config = json!({"chatgpt_base_url":CHATGPT_BASE});
        assert_eq!(classify(&chatgpt, &config, &Value::Null), (Authentication::Chatgpt, Route::NativeChatgpt));
        for config in [
            json!({"model_provider":"gateway"}),
            json!({"openai_base_url":"https://gateway.invalid"}),
            json!({"chatgpt_base_url":"https://chatgpt.com.attacker.invalid/backend-api/"}),
            json!({"chatgpt_base_url":"http://chatgpt.com/backend-api/"}),
            json!({"model_providers":{"openai":{"base_url":"https://gateway.invalid"}}}),
        ] {
            assert_eq!(classify(&chatgpt, &config, &Value::Null).1, Route::Custom);
        }
        assert_eq!(classify(&chatgpt, &config, &json!({"model_provider":"gateway"})).1, Route::Custom);
        assert_eq!(classify(&chatgpt, &Value::Null, &Value::Null).1, Route::Unknown);
        assert_eq!(classify(&json!({"account":{"type":"apiKey"},"requiresOpenaiAuth":true}), &config, &Value::Null),
            (Authentication::ApiKey, Route::ApiKey));
        assert_eq!(classify(&json!({"account":null}), &config, &Value::Null),
            (Authentication::SignedOut, Route::Unknown));
        assert_eq!(classify(&Value::Null, &config, &Value::Null),
            (Authentication::Unknown, Route::Unknown));
        assert_ne!(classify(&chatgpt, &config, &Value::Null),
            classify(&json!({"account":{"type":"apiKey"},"requiresOpenaiAuth":true}), &config, &Value::Null));
        assert_eq!(classify(&json!({"account":{"type":"chatgpt"},"requiresOpenaiAuth":false}), &config, &Value::Null).1,
            Route::Unknown);
    }

    #[test]
    fn codex_probe_rejects_effective_permission_overrides() {
        let mut features: serde_json::Map<_, _> = DISABLED_FEATURES.iter()
            .map(|name| (name.to_string(), Value::Bool(false))).collect();
        features.insert("skip_host_skill_discovery".to_string(), Value::Bool(true));
        let mut status = json!({
            "config": {"approval_policy":"never", "sandbox_mode":"read-only",
                "model_reasoning_effort":"low", "service_tier":"default",
                "web_search":"disabled", "features":features},
            "layers": [
                {"name":{"type":"sessionFlags"}, "config":{}},
                {"name":{"type":"user"}, "config":{"mcp_servers":{"local":{"command":"fixture"}}}},
                {"name":{"type":"system"}, "config":{}}
            ]
        });
        assert!(restrictive_options_verified(&status, &Value::Null));
        assert!(!restrictive_options_verified(&status, &json!({"featureRequirements":{"shell_tool":true}})));
        status["layers"][2]["config"]["mcp_servers"] = json!({"system":{"command":"fixture"}});
        assert!(!restrictive_options_verified(&status, &Value::Null));
    }

    #[test]
    fn codex_probe_rejects_server_requests_and_incomplete_frames() {
        let mut output = io::Cursor::new(b"{\"method\":\"ready\"}\n{\"id\":1,\"result\":{}}\n");
        assert_eq!(rpc_response(&mut output, 1).unwrap(), json!({}));
        let mut output = io::Cursor::new(b"{\"id\":1,\"method\":\"server/request\"}\n");
        assert!(rpc_response(&mut output, 1).is_err());
        let mut output = io::Cursor::new(b"{\"id\":1,\"result\":{}}");
        assert!(rpc_response(&mut output, 1).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn codex_probe_subprocess_uses_only_read_only_requests() {
        let mut command = Command::new("node.exe");
        command.args(["-e", r#"
            const assert = require('node:assert/strict');
            const readline = require('node:readline');
            const args = process.argv.slice(1);
            assert.deepEqual(args.slice(0, 2), ['app-server', '--stdio']);
            assert.ok(args.includes('approval_policy="never"'));
            assert.ok(args.includes('web_search="disabled"'));
            const methods = ['initialize', 'initialized', 'account/read', 'config/read', 'configRequirements/read', 'account/rateLimits/read', 'model/list'];
            readline.createInterface({input:process.stdin}).on('line', line => {
                const {id, method, params} = JSON.parse(line);
                assert.equal(method, methods.shift());
                if (method === 'account/read') assert.equal(params.refreshToken, false);
                if (method === 'config/read') assert.equal(params.includeLayers, true);
                if (id === undefined) return;
                const result = method === 'account/read'
                    ? {account:{type:'chatgpt'}, requiresOpenaiAuth:true}
                    : method === 'config/read' ? {config:{}} : method === 'configRequirements/read'
                        ? {requirements:null} : method === 'account/rateLimits/read' ? {rateLimits:{}} : {data:[], nextCursor:null};
                process.stdout.write(JSON.stringify({id, result})+'\n');
            });
        "#, "--"]);
        let (account, config, requirements, usage, models) = app_server_status(command).unwrap();
        assert_eq!(classify(&account, &config["config"], &requirements["requirements"]).1, Route::NativeChatgpt);
        assert!(usage.unwrap()["rateLimits"].is_object());
        assert!(models.unwrap().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn unavailable_account_rpc_never_supplies_usage() {
        let mut command = Command::new("node.exe");
        command.args(["-e", r#"
            const readline = require('node:readline');
            readline.createInterface({input:process.stdin}).on('line', line => {
                const {id, method} = JSON.parse(line);
                if (id === undefined) return;
                const response = method === 'account/read' ? {id, error:{code:-32000,message:'unavailable'}}
                    : {id, result:{}};
                process.stdout.write(JSON.stringify(response)+'\n');
            });
        "#, "--"]);
        assert!(app_server_status(command).is_none());
    }

    #[test]
    fn codex_probe_detects_private_global_instructions_without_loading_them() {
        let scratch = ProbeDirectory::create().unwrap();
        let environment = vec![("CODEX_HOME".into(), scratch.0.as_os_str().into())];
        assert!(!may_load_global_instructions(&environment));
        fs::write(scratch.0.join("AGENTS.md"), b"synthetic private instruction").unwrap();
        assert!(may_load_global_instructions(&environment));
    }
}

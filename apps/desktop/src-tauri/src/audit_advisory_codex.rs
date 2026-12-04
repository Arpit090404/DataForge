use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::process::Process;
use crate::{error, Result};

const CHATGPT_BASE: &str = "https://chatgpt.com/backend-api/";
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_RPC_BYTES: u64 = 512 * 1024;
const MAX_BINARY_BYTES: u64 = 512 * 1024 * 1024;
const DISABLED_FEATURES: &[&str] = &[
    "apps", "browser_use", "in_app_browser", "hooks", "plugins", "memories", "multi_agent",
    "multi_agent_v2", "shell_tool", "shell_snapshot", "unified_exec", "code_mode", "goals",
    "image_generation", "view_image", "skill_mcp_dependency_install", "skill_search", "standalone_web_search",
];
const BASE_CONFIG: &[&str] = &[
    r#"approval_policy="never""#,
    r#"sandbox_mode="read-only""#,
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
    spending_policy_verified: bool,
    harness_id: Option<String>,
    #[serde(skip)]
    executable: Option<PathBuf>,
    #[serde(skip)]
    auth_store: Option<&'static str>,
    #[serde(skip)]
    environment: Vec<(OsString, OsString)>,
}

impl Diagnostic {
    pub(super) fn harness_id(&self) -> Option<&str> {
        self.harness_id.as_deref()
    }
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
    for config in BASE_CONFIG {
        command.args(["--config", config]);
    }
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

fn rpc_write(stdin: &mut ChildStdin, value: Value) -> io::Result<()> {
    serde_json::to_writer(&mut *stdin, &value)?;
    stdin.write_all(b"\n")?;
    stdin.flush()
}

fn rpc_response(output: &mut impl BufRead, id: u64) -> io::Result<Value> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Invalid Codex diagnostic response");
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

fn app_server_status(mut command: Command) -> Option<(Value, Value, Value)> {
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
        Ok((account, config, requirements))
    }, false)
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
    } else if [config, requirements].into_iter().any(|layer| {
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
    }) {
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

fn restrictive_options_verified(status: &Value, requirements: &Value) -> bool {
    let config = &status["config"];
    let Some(layers) = status["layers"].as_array() else { return false };
    !layers.is_empty() &&
        config["approval_policy"] == "never" &&
        config["sandbox_mode"] == "read-only" &&
        config["web_search"] == "disabled" &&
        config["features"]["skip_host_skill_discovery"] == true &&
        DISABLED_FEATURES.iter().all(|name| {
            config["features"][name] == false && requirements["featureRequirements"][name] != true
        }) &&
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
        spending_policy_verified: false,
        harness_id: None,
        executable,
        auth_store: None,
        environment,
    };
    let Some(binary) = diagnostic.executable.as_deref() else { return Ok(diagnostic) };
    let scratch = ProbeDirectory::create()?;
    let command_here = || command(binary, &diagnostic.environment, &scratch.0);
    diagnostic.version = cli_version(command_here());
    if let Some(version) = diagnostic.version.as_deref() {
        if let Some((account, config, requirements)) = app_server_status(command_here()) {
            let Some(requirements) = requirements.get("requirements") else { return Ok(diagnostic) };
            (diagnostic.authentication, diagnostic.route) = classify(&account, &config["config"], requirements);
            diagnostic.restrictive_options_verified = restrictive_options_verified(&config, requirements);
            diagnostic.global_instructions_present = may_load_global_instructions(&diagnostic.environment);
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
    Ok(diagnostic)
}

pub(super) fn review_command(diagnostic: &Diagnostic, scratch: &Path, schema: &Path) -> Result<Command> {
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
    restrictive_config(&mut command);
    command.args(["--config", r#"model_provider="openai""#,
        "--config", r#"forced_login_method="chatgpt""#,
        "--config", &format!("chatgpt_base_url=\"{CHATGPT_BASE}\""),
        "--config", "hide_agent_reasoning=true"]);
    if let Some(store) = diagnostic.auth_store {
        command.args(["--config", &format!("cli_auth_credentials_store=\"{store}\"")]);
    }
    command.arg("-C").arg(scratch).arg("--output-schema").arg(schema).arg("-");
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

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
            const methods = ['initialize', 'initialized', 'account/read', 'config/read', 'configRequirements/read'];
            readline.createInterface({input:process.stdin}).on('line', line => {
                const {id, method, params} = JSON.parse(line);
                assert.equal(method, methods.shift());
                if (method === 'account/read') assert.equal(params.refreshToken, false);
                if (method === 'config/read') assert.equal(params.includeLayers, true);
                if (id === undefined) return;
                const result = method === 'account/read'
                    ? {account:{type:'chatgpt'}, requiresOpenaiAuth:true}
                    : method === 'config/read' ? {config:{}} : {requirements:null};
                process.stdout.write(JSON.stringify({id, result})+'\n');
            });
        "#, "--"]);
        let (account, config, requirements) = app_server_status(command).unwrap();
        assert_eq!(classify(&account, &config["config"], &requirements["requirements"]).1, Route::NativeChatgpt);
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

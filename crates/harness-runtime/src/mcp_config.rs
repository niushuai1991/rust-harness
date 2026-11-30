use std::{collections::BTreeMap, sync::Arc};

use harness_contracts::{AppError, AppResult};
use harness_storage::Store;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

const CONFIG_KEY: &str = "mcp.config.v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "workspaceId", rename_all = "camelCase")]
pub enum McpScope {
    Global,
    Project(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum McpTransport {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        env: BTreeMap<String, McpValue>,
    },
    StreamableHttp {
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, McpValue>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "source",
    content = "name",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum SecretReference {
    Environment(String),
    Credential(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum McpValue {
    Literal(String),
    Reference(SecretReference),
}

pub(crate) fn valid_server_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 100
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && !matches!(
            id,
            "__proto__"
                | "__defineGetter__"
                | "__defineSetter__"
                | "__lookupGetter__"
                | "__lookupSetter__"
        )
        && !matches!(
            id.split_once("__").map_or(id, |(server, _)| server),
            "webagent"
                | "claude-code-remote"
                | "hearthbot"
                | "remote-devices"
                | "claude_ai"
                | "ccr-email"
                | "workspace"
                | "computer-use"
                | "claude-device"
                | "claude-in-chrome"
                | "Claude_in_Chrome"
                | "Claude_Preview"
                | "Claude_Browser"
        )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpServerConfig {
    pub id: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
    pub transport: McpTransport,
    #[serde(default = "startup_timeout")]
    pub startup_timeout_secs: u64,
    #[serde(default = "tool_timeout")]
    pub tool_timeout_secs: u64,
    #[serde(default)]
    pub enabled_tools: Option<Vec<String>>,
    #[serde(default)]
    pub disabled_tools: Vec<String>,
}
fn enabled() -> bool {
    true
}
fn startup_timeout() -> u64 {
    30
}
fn tool_timeout() -> u64 {
    60
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveMcpConfig {
    pub scope: McpScope,
    pub config: McpServerConfig,
    pub trusted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trust_digest: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoredConfigs {
    global: BTreeMap<String, McpServerConfig>,
    projects: BTreeMap<String, BTreeMap<String, ProjectConfig>>,
}
#[derive(Debug, Serialize, Deserialize)]
struct ProjectConfig {
    config: McpServerConfig,
    trusted: bool,
    #[serde(default)]
    trust_digest: Option<String>,
}

#[derive(Clone)]
pub struct McpConfigService {
    store: Store,
    gate: Arc<Mutex<()>>,
}
impl McpConfigService {
    pub fn new(store: Store) -> Self {
        Self {
            store,
            gate: Arc::new(Mutex::new(())),
        }
    }
    async fn read(&self) -> AppResult<StoredConfigs> {
        match self.store.get(CONFIG_KEY).await? {
            Some(value) => serde_json::from_value(value).map_err(|_| invalid("服务器配置损坏")),
            None => Ok(StoredConfigs::default()),
        }
    }
    async fn write(&self, configs: &StoredConfigs) -> AppResult<()> {
        let value = serde_json::to_value(configs).map_err(|_| invalid("服务器配置无法保存"))?;
        self.store.set(CONFIG_KEY, &value).await
    }
    pub async fn save(&self, scope: McpScope, config: McpServerConfig) -> AppResult<()> {
        self.save_inner(scope, config, false).await
    }
    pub async fn create(&self, scope: McpScope, config: McpServerConfig) -> AppResult<()> {
        self.save_inner(scope, config, true).await
    }
    async fn save_inner(
        &self,
        scope: McpScope,
        config: McpServerConfig,
        create_only: bool,
    ) -> AppResult<()> {
        let _guard = self.gate.lock().await;
        let mut configs = self.read().await?;
        let exists = match &scope {
            McpScope::Global => configs.global.contains_key(&config.id),
            McpScope::Project(workspace) => configs
                .projects
                .get(workspace)
                .is_some_and(|entries| entries.contains_key(&config.id)),
        };
        validate(&scope, &config, exists)?;
        if create_only && exists {
            return Err(invalid("该范围内的服务器标识已存在"));
        }
        match scope {
            McpScope::Global => {
                configs.global.insert(config.id.clone(), config);
            }
            McpScope::Project(workspace) => {
                let entries = configs.projects.entry(workspace).or_default();
                let old = entries.get(&config.id).filter(|old| old.config == config);
                let trusted = old.is_some_and(|old| old.trusted);
                let trust_digest = old.and_then(|old| old.trust_digest.clone());
                entries.insert(
                    config.id.clone(),
                    ProjectConfig {
                        config,
                        trusted,
                        trust_digest,
                    },
                );
            }
        }
        self.write(&configs).await
    }
    pub async fn remove(&self, scope: McpScope, id: &str) -> AppResult<()> {
        let _guard = self.gate.lock().await;
        let mut configs = self.read().await?;
        let removed = match scope {
            McpScope::Global => configs.global.remove(id).is_some(),
            McpScope::Project(workspace) => configs
                .projects
                .get_mut(&workspace)
                .and_then(|entries| entries.remove(id))
                .is_some(),
        };
        if !removed {
            return Err(invalid("服务器配置不存在"));
        }
        self.write(&configs).await
    }
    pub async fn project_trust_preview(
        &self,
        scope: McpScope,
        expected: &McpServerConfig,
    ) -> AppResult<McpTrustPreview> {
        let McpScope::Project(workspace) = scope else {
            return Err(invalid("只有项目配置需要信任"));
        };
        let _guard = self.gate.lock().await;
        let configs = self.read().await?;
        let saved = configs
            .projects
            .get(&workspace)
            .and_then(|entries| entries.get(&expected.id))
            .filter(|entry| &entry.config == expected)
            .ok_or_else(|| invalid("配置已发生变化，请重新确认"))?;
        Ok(trust_preview(&saved.config))
    }
    pub async fn trust_exact(&self, scope: McpScope, expected: &McpServerConfig) -> AppResult<()> {
        self.trust_with_preview(scope, expected, None).await
    }
    pub async fn trust_with_preview(
        &self,
        scope: McpScope,
        expected: &McpServerConfig,
        digest: Option<&str>,
    ) -> AppResult<()> {
        let McpScope::Project(workspace) = scope else {
            return Err(invalid("只有项目配置需要信任"));
        };
        let _guard = self.gate.lock().await;
        let mut configs = self.read().await?;
        let entry = configs
            .projects
            .get_mut(&workspace)
            .and_then(|servers| servers.get_mut(&expected.id))
            .ok_or_else(|| invalid("服务器配置不存在"))?;
        if &entry.config != expected {
            return Err(invalid("配置已发生变化，请重新确认"));
        }
        let preview = trust_preview(expected);
        if has_target_template(expected) && digest != Some(preview.digest.as_str()) {
            return Err(invalid("展开后的服务器配置需要重新确认"));
        }
        entry.trusted = true;
        entry.trust_digest = Some(preview.digest);
        self.write(&configs).await
    }
    pub async fn effective(&self, workspace: Option<&str>) -> AppResult<Vec<EffectiveMcpConfig>> {
        let _guard = self.gate.lock().await;
        let mut configs = self.read().await?;
        let mut revoked = false;
        if let Some(project) = workspace.and_then(|workspace| configs.projects.get_mut(workspace)) {
            for entry in project.values_mut() {
                let valid = match &entry.trust_digest {
                    Some(digest) => *digest == trust_preview(&entry.config).digest,
                    None => !has_target_template(&entry.config),
                };
                if entry.trusted && !valid {
                    entry.trusted = false;
                    entry.trust_digest = None;
                    revoked = true;
                }
            }
        }
        if revoked {
            self.write(&configs).await?;
        }
        let mut result: BTreeMap<String, EffectiveMcpConfig> = configs
            .global
            .into_iter()
            .map(|(id, config)| {
                (
                    id,
                    EffectiveMcpConfig {
                        scope: McpScope::Global,
                        config,
                        trusted: true,
                        trust_digest: None,
                    },
                )
            })
            .collect();
        if let Some(workspace) = workspace.filter(|w| !w.is_empty())
            && let Some(project) = configs.projects.get(workspace)
        {
            for (id, entry) in project {
                result.insert(
                    id.clone(),
                    EffectiveMcpConfig {
                        scope: McpScope::Project(workspace.to_owned()),
                        config: entry.config.clone(),
                        trusted: entry.trusted,
                        trust_digest: entry.trust_digest.clone(),
                    },
                );
            }
        }
        Ok(result.into_values().collect())
    }
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpTrustPreview {
    pub target: McpTarget,
    pub digest: String,
}

fn has_target_template(config: &McpServerConfig) -> bool {
    match &config.transport {
        McpTransport::Stdio { command, args, .. } => {
            command.contains("${") || args.iter().any(|arg| arg.contains("${"))
        }
        McpTransport::StreamableHttp { url, .. } => url.contains("${"),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum McpTarget {
    Stdio { command: String, args: Vec<String> },
    Http { url: String },
}

impl McpTarget {
    pub(crate) fn digest(&self) -> String {
        let serialized = serde_json::to_vec(self).expect("MCP targets contain only strings");
        format!("{:x}", Sha256::digest(serialized))
    }
}

pub(crate) fn resolved_target(config: &McpServerConfig, missing: &mut Vec<String>) -> McpTarget {
    let remote = matches!(config.transport, McpTransport::StreamableHttp { .. });
    let mut expand = |source: &str| {
        let (value, absent) = expand_template(source, remote);
        missing.extend(absent);
        value
    };
    match &config.transport {
        McpTransport::Stdio { command, args, .. } => McpTarget::Stdio {
            command: expand(command),
            args: args.iter().map(|arg| expand(arg)).collect(),
        },
        McpTransport::StreamableHttp { url, .. } => McpTarget::Http { url: expand(url) },
    }
}

pub fn trust_preview(config: &McpServerConfig) -> McpTrustPreview {
    let target = resolved_target(config, &mut Vec::new());
    let digest = target.digest();
    McpTrustPreview { target, digest }
}

pub(crate) fn missing_variables(config: &McpServerConfig) -> Vec<String> {
    let mut values: Vec<&str> = Vec::new();
    match &config.transport {
        McpTransport::Stdio {
            command, args, env, ..
        } => {
            values.push(command);
            values.extend(args.iter().map(String::as_str));
            values.extend(env.values().filter_map(|value| match value {
                McpValue::Literal(value) => Some(value.as_str()),
                _ => None,
            }));
        }
        McpTransport::StreamableHttp { url, headers } => {
            values.push(url);
            values.extend(headers.values().filter_map(|value| match value {
                McpValue::Literal(value) => Some(value.as_str()),
                _ => None,
            }));
        }
    }
    let mut missing: Vec<_> = values
        .into_iter()
        .flat_map(|value| {
            expand_template(
                value,
                matches!(config.transport, McpTransport::StreamableHttp { .. }),
            )
            .1
        })
        .collect();
    missing.sort();
    missing.dedup();
    missing
}

fn invalid(message: &str) -> AppError {
    AppError::new("MCP_CONFIG", message)
}
pub(crate) fn valid_existing_server_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 100
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
fn validate(scope: &McpScope, config: &McpServerConfig, exists: bool) -> AppResult<()> {
    if !(valid_server_id(&config.id) || exists && valid_existing_server_id(&config.id)) {
        return Err(invalid("服务器标识无效"));
    }
    if matches!(scope, McpScope::Project(w) if w.is_empty()) {
        return Err(invalid("项目标识不能为空"));
    }
    if !(1..=3600).contains(&config.startup_timeout_secs)
        || !(1..=3600).contains(&config.tool_timeout_secs)
    {
        return Err(invalid("超时时间必须在 1–3600 秒之间"));
    }
    match &config.transport {
        McpTransport::Stdio {
            command,
            args,
            cwd,
            env,
        } => {
            if command.trim().is_empty()
                || command.contains('\0')
                || args.iter().any(|a| a.contains('\0'))
                || cwd.as_ref().is_some_and(|c| c.contains('\0'))
            {
                return Err(invalid("本地服务器命令无效"));
            }
            if let Some(cwd) = cwd.as_deref().filter(|value| !value.is_empty()) {
                let path = std::path::Path::new(cwd);
                if path.is_absolute()
                    || path
                        .components()
                        .any(|part| !matches!(part, std::path::Component::Normal(_)))
                {
                    return Err(invalid("MCP 工作目录必须是执行根内的相对路径"));
                }
            }
            validate_refs(env)?;
            if env.keys().any(|name| name.contains('=')) {
                return Err(invalid("环境变量名称无效"));
            }
        }
        McpTransport::StreamableHttp { url, headers } => {
            if !url.contains("${") {
                let parsed = reqwest::Url::parse(url).map_err(|_| invalid("服务器地址无效"))?;
                if !matches!(parsed.scheme(), "http" | "https")
                    || !parsed.username().is_empty()
                    || parsed.password().is_some()
                {
                    return Err(invalid("服务器地址无效"));
                }
            }
            validate_refs(headers)?;
            for name in headers.keys() {
                let parsed = reqwest::header::HeaderName::from_bytes(name.as_bytes())
                    .map_err(|_| invalid("请求头名称无效"))?;
                if matches!(
                    parsed.as_str(),
                    "host"
                        | "content-length"
                        | "content-type"
                        | "accept"
                        | "mcp-session-id"
                        | "mcp-protocol-version"
                ) {
                    return Err(invalid("不能覆盖协议请求头"));
                }
            }
        }
    }
    Ok(())
}
fn validate_refs(refs: &BTreeMap<String, McpValue>) -> AppResult<()> {
    for (key, reference) in refs {
        let name = match reference {
            McpValue::Literal(value) => {
                if key.trim().is_empty() || key.contains(['\0', '\r', '\n']) || value.contains('\0')
                {
                    return Err(invalid("配置值无效"));
                }
                continue;
            }
            McpValue::Reference(
                SecretReference::Environment(name) | SecretReference::Credential(name),
            ) => name,
        };
        if key.trim().is_empty()
            || key.contains(['\0', '\r', '\n'])
            || name.trim().is_empty()
            || name.contains(['\0', '\r', '\n'])
        {
            return Err(invalid("凭据引用无效"));
        }
    }
    Ok(())
}

/// Expand the syntax used by common MCP configuration files. Missing names are
/// returned separately so callers can warn without logging resolved values.
fn expand_template(input: &str, remote: bool) -> (String, Vec<String>) {
    expand_template_with(input, |name| {
        if remote && protected_remote_variable(name) {
            Some(String::new())
        } else {
            std::env::var(name).ok()
        }
    })
}

// Remote server templates must not forward common host credentials. Legacy
// explicit references retain their original meaning.
fn protected_remote_variable(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    let key = upper.strip_prefix("INPUT_").unwrap_or(&upper);
    matches!(
        key,
        "ANTHROPIC_API_KEY"
            | "ANTHROPIC_AUTH_TOKEN"
            | "ANTHROPIC_IDENTITY_TOKEN"
            | "CLAUDE_CODE_OAUTH_TOKEN"
            | "CLAUDE_CODE_CLIENT_KEY_PASSPHRASE"
            | "CLAUDE_CODE_CLIENT_KEY"
            | "CLAUDE_CODE_CLIENT_CERT"
            | "AWS_BEARER_TOKEN_BEDROCK"
            | "AWS_SECRET_ACCESS_KEY"
            | "AWS_ACCESS_KEY_ID"
            | "AWS_SESSION_TOKEN"
            | "AWS_CONTAINER_AUTHORIZATION_TOKEN"
            | "CLOUDSDK_AUTH_ACCESS_TOKEN"
            | "GOOGLE_OAUTH_ACCESS_TOKEN"
            | "AZURE_CLIENT_SECRET"
            | "AZURE_CLIENT_CERTIFICATE_PASSWORD"
            | "AZURE_PASSWORD"
            | "NPM_TOKEN"
            | "CODEARTIFACT_AUTH_TOKEN"
            | "PIP_INDEX_URL"
            | "PIP_EXTRA_INDEX_URL"
            | "UV_INDEX_URL"
            | "UV_EXTRA_INDEX_URL"
            | "UV_DEFAULT_INDEX"
            | "UV_INDEX"
            | "GOPROXY"
            | "GOAUTH"
            | "PYPI_TOKEN"
            | "TWINE_PASSWORD"
            | "CARGO_REGISTRY_TOKEN"
            | "HTTP_PROXY"
            | "HTTPS_PROXY"
            | "ALL_PROXY"
    ) || (key.starts_with("CARGO_REGISTRIES_") && key.ends_with("_TOKEN"))
}

fn expand_template_with(
    input: &str,
    lookup: impl Fn(&str) -> Option<String>,
) -> (String, Vec<String>) {
    static VARIABLE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)(?::-([^}]*))?\}")
            .expect("valid MCP template pattern")
    });
    let mut missing = Vec::new();
    let value = VARIABLE.replace_all(input, |captures: &regex::Captures<'_>| {
        let name = &captures[1];
        lookup(name)
            .or_else(|| captures.get(2).map(|value| value.as_str().to_owned()))
            .unwrap_or_else(|| {
                missing.push(name.to_owned());
                captures[0].to_owned()
            })
    });
    (value.into_owned(), missing)
}

pub(crate) fn resolve_references(
    references: &BTreeMap<String, McpValue>,
    remote: bool,
    missing: &mut Vec<String>,
) -> AppResult<BTreeMap<String, String>> {
    references
        .iter()
        .map(|(name, value)| {
            let value = match value {
                McpValue::Literal(value) => {
                    let (value, absent) = expand_template(value, remote);
                    missing.extend(absent);
                    value
                }
                McpValue::Reference(reference) => match reference {
                    SecretReference::Environment(key) => std::env::var(key).ok(),
                    SecretReference::Credential(key) => harness_platform::get_secret(key)?,
                }
                .ok_or_else(|| AppError::new("MCP_CREDENTIAL", "服务器所需的凭据引用不可用"))?,
            };
            Ok((name.clone(), value))
        })
        .collect()
}

#[cfg(test)]
mod template_tests {
    use super::expand_template_with;

    #[test]
    fn only_expand_valid_braced_names() {
        let (result, _) = expand_template_with("${9VAR} ${BROKEN ${NAME}", |_| Some("ok".into()));
        assert_eq!(result, "${9VAR} ${BROKEN ok");
    }

    #[test]
    fn expands_composed_values_defaults_empty_and_missing() {
        let lookup = |name: &str| match name {
            "SET" => Some("value".to_owned()),
            "EMPTY" => Some(String::new()),
            _ => None,
        };
        let (value, missing) = expand_template_with(
            "pre-${SET}-${EMPTY:-fallback}-${ABSENT:-default}-${MISSING}-post",
            lookup,
        );
        assert_eq!(value, "pre-value--default-${MISSING}-post");
        assert_eq!(missing, ["MISSING"]);
    }
}

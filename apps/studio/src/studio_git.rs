//! Project Git settings and explicit, independent remote creation and local attachment.
//! Neither operation fetches, stages, commits, or pushes project files.

use git2::{ErrorCode, Remote, Repository, RepositoryInitOptions, RepositoryOpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::time::Duration;
use url::Url;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GitProvider {
    #[default]
    GitHub,
    GitLab,
    Gitea,
    Forgejo,
}

impl GitProvider {
    pub fn label(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::GitLab => "GitLab",
            Self::Gitea => "Gitea",
            Self::Forgejo => "Forgejo",
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::GitHub => "https://github.com",
            Self::GitLab => "https://gitlab.com",
            Self::Gitea | Self::Forgejo => "",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitConfig {
    pub provider: GitProvider,
    pub base_url: String,
    pub namespace: String,
    pub repository: String,
    pub remote_name: String,
    pub remote_url: Option<String>,
    /// Name of an environment variable, never its value. An explicit token takes precedence.
    pub token_env: Option<String>,
}

impl Default for GitConfig {
    fn default() -> Self {
        Self {
            provider: GitProvider::default(),
            base_url: String::new(),
            namespace: String::new(),
            repository: String::new(),
            remote_name: "origin".into(),
            remote_url: None,
            token_env: None,
        }
    }
}

impl GitConfig {
    /// Checks settings before writing them to disk, without requiring a complete setup.
    pub fn validate_for_save(&self) -> Result<(), GitError> {
        if !self.base_url.trim().is_empty() {
            https_url(&self.base_url)?;
        }
        let namespace = self.namespace.trim();
        if !namespace.is_empty()
            && (!namespace.split('/').all(slug)
                || (self.provider != GitProvider::GitLab && namespace.contains('/')))
        {
            return Err(GitError::Invalid(
                "use an organization name, or a full group path on GitLab",
            ));
        }
        if !self.repository.trim().is_empty() && !slug(self.repository.trim()) {
            return Err(GitError::Invalid(
                "use a repository name with only letters, numbers, dots, hyphens, and underscores",
            ));
        }
        if !self.remote_name.trim().is_empty() {
            validate_remote_name(self.remote_name.trim())?;
        }
        if let Some(remote) = nonempty(self.remote_url.as_deref()) {
            validate_remote_url(remote)?;
        }
        if let Some(name) = nonempty(self.token_env.as_deref()) {
            let mut bytes = name.bytes();
            if !bytes
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                || !bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return Err(GitError::Invalid("use an environment variable name"));
            }
        }
        for field in [
            Some(self.base_url.as_str()),
            Some(self.namespace.as_str()),
            Some(self.repository.as_str()),
            Some(self.remote_name.as_str()),
            self.remote_url.as_deref(),
            self.token_env.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if field.chars().any(char::is_control) {
                return Err(GitError::Invalid(
                    "settings cannot contain control characters",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("enter a token or select an environment variable containing one")]
    MissingToken,
    #[error("the selected token environment variable is missing or unreadable")]
    TokenEnvironment,
    #[error("{provider} {action} request failed (HTTP {status})")]
    Http {
        provider: &'static str,
        action: &'static str,
        status: u16,
    },
    #[error("{provider} {action} request could not be completed over HTTPS")]
    Transport {
        provider: &'static str,
        action: &'static str,
    },
    #[error("{provider} returned an unexpected response for {action}")]
    Response {
        provider: &'static str,
        action: &'static str,
    },
    #[error("the project is not the root of a Git working tree")]
    WorktreeRoot,
    #[error("cannot change Git configuration stored outside the project")]
    ExternalConfig,
    #[error("the selected Git remote already exists with a different URL; choose another name")]
    RemoteConflict,
    #[error("could not {0}")]
    Local(&'static str),
}

/// Creates an empty private repository on the selected host and returns its HTTPS clone URL.
/// No local configuration is changed. This blocking function belongs on a worker thread.
pub fn create_private_repository(
    config: &GitConfig,
    token: Option<&str>,
) -> Result<String, GitError> {
    let agent = http_agent(true);
    create_with(config, token, |provider, action, url, auth, body| {
        request_json(&agent, provider, action, url, auth, body)
    })
}

fn http_agent(https_only: bool) -> ureq::Agent {
    let builder = ureq::Agent::config_builder()
        .https_only(https_only)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .user_agent("Arcana-Studio");
    // The local HTTP fixture cannot depend on the user's proxy configuration.
    let builder = if https_only {
        builder
    } else {
        builder.proxy(None)
    };
    builder.build().new_agent()
}

fn create_with(
    config: &GitConfig,
    token: Option<&str>,
    mut request: impl FnMut(
        GitProvider,
        &'static str,
        &Url,
        (&str, &str),
        Option<Value>,
    ) -> Result<Value, GitError>,
) -> Result<String, GitError> {
    config.validate_for_save()?;
    let provider = config.provider;
    let base = nonempty(Some(&config.base_url)).unwrap_or_else(|| provider.default_base_url());
    let base = https_url(base)?;
    let namespace = config.namespace.trim();
    let name = config.repository.trim();
    if name.is_empty() {
        return Err(GitError::Invalid("enter a repository name"));
    }
    let env_token;
    let token = if let Some(token) = nonempty(token) {
        token
    } else if let Some(var) = nonempty(config.token_env.as_deref()) {
        env_token = env::var(var).map_err(|_| GitError::TokenEnvironment)?;
        env_token.trim()
    } else {
        return Err(GitError::MissingToken);
    };
    if token.is_empty() || token.len() > 8192 || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(GitError::Invalid("enter a valid API token"));
    }
    let prefixed_token;
    let auth = match provider {
        GitProvider::GitHub => {
            prefixed_token = format!("Bearer {token}");
            ("Authorization", prefixed_token.as_str())
        }
        GitProvider::GitLab => ("PRIVATE-TOKEN", token),
        GitProvider::Gitea | GitProvider::Forgejo => {
            prefixed_token = format!("token {token}");
            ("Authorization", prefixed_token.as_str())
        }
    };
    let (endpoint, payload, clone_key) = match provider {
        GitProvider::GitHub => {
            let api = if base.origin().ascii_serialization() == "https://github.com"
                && base.path() == "/"
            {
                Url::parse("https://api.github.com").expect("static GitHub API URL")
            } else {
                append(&base, &["api", "v3"])
            };
            let endpoint = if namespace.is_empty() {
                append(&api, &["user", "repos"])
            } else {
                append(&api, &["orgs", namespace, "repos"])
            };
            (
                endpoint,
                json!({"name": name, "private": true, "auto_init": false}),
                "clone_url",
            )
        }
        GitProvider::GitLab => {
            let api = append(&base, &["api", "v4"]);
            let mut payload = json!({
                "name": name, "path": name, "visibility": "private", "initialize_with_readme": false
            });
            if !namespace.is_empty() {
                let namespace_url = append(&api, &["namespaces", namespace]);
                let response = request(provider, "namespace lookup", &namespace_url, auth, None)?;
                let id =
                    response["id"]
                        .as_u64()
                        .filter(|id| *id > 0)
                        .ok_or(GitError::Response {
                            provider: provider.label(),
                            action: "namespace lookup",
                        })?;
                payload["namespace_id"] = json!(id);
            }
            (append(&api, &["projects"]), payload, "http_url_to_repo")
        }
        GitProvider::Gitea | GitProvider::Forgejo => {
            let api = append(&base, &["api", "v1"]);
            let endpoint = if namespace.is_empty() {
                append(&api, &["user", "repos"])
            } else {
                append(&api, &["orgs", namespace, "repos"])
            };
            (
                endpoint,
                json!({"name": name, "private": true, "auto_init": false}),
                "clone_url",
            )
        }
    };
    let response = request(
        provider,
        "repository creation",
        &endpoint,
        auth,
        Some(payload),
    )?;
    let unexpected = || GitError::Response {
        provider: provider.label(),
        action: "repository creation (check your server before retrying)",
    };
    let private = match provider {
        GitProvider::GitLab => response["visibility"].as_str() == Some("private"),
        _ => response["private"].as_bool() == Some(true),
    };
    if !private {
        return Err(unexpected());
    }
    let clone = response[clone_key].as_str().ok_or_else(unexpected)?;
    let clone = https_url(clone).map_err(|_| unexpected())?;
    if clone.origin() != base.origin() {
        return Err(unexpected());
    }
    Ok(clone.into())
}

fn request_json(
    agent: &ureq::Agent,
    provider: GitProvider,
    action: &'static str,
    url: &Url,
    (auth_header, auth_value): (&str, &str),
    body: Option<Value>,
) -> Result<Value, GitError> {
    let response = match body {
        Some(body) => agent
            .post(url.as_str())
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .header(auth_header, auth_value)
            .send(body.to_string()),
        None => agent
            .get(url.as_str())
            .header("Accept", "application/json")
            .header(auth_header, auth_value)
            .call(),
    };
    // Do not surface HTTP-client error details or untrusted server response bodies:
    // they may contain request credentials or text intended to mislead the caller.
    let mut response = response.map_err(|_| GitError::Transport {
        provider: provider.label(),
        action,
    })?;
    let status = response.status();
    if !status.is_success() {
        return Err(GitError::Http {
            provider: provider.label(),
            action,
            status: status.as_u16(),
        });
    }
    let body = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_vec()
        .map_err(|_| GitError::Response {
            provider: provider.label(),
            action,
        })?;
    serde_json::from_slice(&body).map_err(|_| GitError::Response {
        provider: provider.label(),
        action,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GitAttachment {
    pub initialized: bool,
    pub remote_added: bool,
}

/// Open a Git working tree rooted at `project_root`, or initialize it if one does not exist.
/// If supplied, add a remote without contacting it. An existing remote is never overwritten.
pub fn attach_remote(project_root: &Path, config: &GitConfig) -> Result<GitAttachment, GitError> {
    config.validate_for_save()?;
    let url = nonempty(config.remote_url.as_deref());
    let name = config.remote_name.trim();
    if url.is_some() {
        validate_remote_name(name)?;
    }
    let root = project_root
        .canonicalize()
        .ok()
        .filter(|p| p.is_dir())
        .ok_or(GitError::Local("open the project directory"))?;
    let flags = RepositoryOpenFlags::CROSS_FS;
    let (repo, initialized) = match Repository::open_ext(&root, flags, std::iter::empty::<&OsStr>())
    {
        Ok(repo) => (repo, false),
        Err(error) if error.code() == ErrorCode::NotFound => {
            // Never initialize over an existing but invalid marker, including dangling symlinks.
            match fs::symlink_metadata(root.join(".git")) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                _ => return Err(GitError::Local("open the existing .git metadata")),
            }
            let mut options = RepositoryInitOptions::new();
            options.no_reinit(true).external_template(false);
            let repo = Repository::init_opts(&root, &options)
                .map_err(|_| GitError::Local("initialize Git in the project"))?;
            (repo, true)
        }
        Err(_) => return Err(GitError::Local("open the Git repository")),
    };
    if repo
        .workdir()
        .and_then(|p| p.canonicalize().ok())
        .as_deref()
        != Some(root.as_path())
    {
        return Err(GitError::WorktreeRoot);
    }

    let mut attachment = GitAttachment {
        initialized,
        remote_added: false,
    };
    if let Some(url) = url {
        match repo.find_remote(name) {
            Ok(remote) if remote.url_bytes() == url.as_bytes() => return Ok(attachment),
            Ok(_) => return Err(GitError::RemoteConflict),
            Err(error) if error.code() == ErrorCode::NotFound => {}
            Err(_) => return Err(GitError::Local("read the existing Git remotes")),
        }
        let git_dir = root.join(".git");
        let config_path = git_dir.join("config");
        if repo.path().canonicalize().ok().as_ref() != Some(&git_dir)
            || repo.commondir().canonicalize().ok().as_ref() != Some(&git_dir)
            || !fs::symlink_metadata(&git_dir).is_ok_and(|m| m.is_dir())
            || !fs::symlink_metadata(config_path).is_ok_and(|m| m.is_file())
        {
            return Err(GitError::ExternalConfig);
        }
        repo.remote(name, url)
            .map_err(|_| GitError::Local("add the Git remote"))?;
        attachment.remote_added = true;
    }
    Ok(attachment)
}

fn nonempty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn slug(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn append(base: &Url, segments: &[&str]) -> Url {
    let mut url = base.clone();
    url.path_segments_mut()
        .expect("validated HTTPS base URL")
        .pop_if_empty()
        .extend(segments);
    url
}

fn https_url(value: &str) -> Result<Url, GitError> {
    let error =
        || GitError::Invalid("use an HTTPS URL without credentials, a query, or a fragment");
    clean_url(value.trim(), "https", "").ok_or_else(error)
}

fn clean_url(value: &str, scheme: &str, allowed_user: &str) -> Option<Url> {
    let rest = value.strip_prefix(scheme)?.strip_prefix("://")?;
    let authority = rest.split('/').next()?;
    if authority.is_empty()
        || authority.contains('@') && (allowed_user.is_empty() || !authority.starts_with("git@"))
        || value
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b"\\?#".contains(&b))
        || value.chars().any(char::is_control)
    {
        return None;
    }
    let url = Url::parse(value).ok()?;
    (url.scheme() == scheme
        && url.host_str().is_some()
        && (url.username().is_empty() || url.username() == allowed_user)
        && url.password().is_none())
    .then_some(url)
}

fn validate_remote_url(value: &str) -> Result<(), GitError> {
    // Restrict Git to normal HTTPS/SSH transports. SCP-like URLs allow only Git's
    // standard SSH username; no token-like usernames, passwords, or URL suffixes.
    let scp = value.strip_prefix("git@").and_then(|rest| {
        let (host, path) = rest.split_once(':')?;
        if host.is_empty() || host.contains(['/', '@']) || path.is_empty() {
            return None;
        }
        clean_url(&format!("ssh://git@{host}/{path}"), "ssh", "git")
    });
    if clean_url(value, "https", "").is_some()
        || clean_url(value, "ssh", "git").is_some()
        || scp.is_some()
    {
        Ok(())
    } else {
        Err(GitError::Invalid(
            "use an HTTPS or SSH Git remote without credentials, a query, or a fragment",
        ))
    }
}

fn validate_remote_name(name: &str) -> Result<(), GitError> {
    if !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
        && !name.starts_with('-')
        && Remote::is_valid_name(name)
    {
        Ok(())
    } else {
        Err(GitError::Invalid("enter a valid Git remote name"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;

    const TOKEN: &str = "fixture-token";
    const EXISTING: &str = "https://example.invalid/team/existing.git";

    fn config(provider: GitProvider, base_url: &str, namespace: &str) -> GitConfig {
        GitConfig {
            provider,
            base_url: base_url.into(),
            namespace: namespace.into(),
            repository: "my-project".into(),
            ..GitConfig::default()
        }
    }

    #[test]
    fn github_personal_and_enterprise_organization_requests_are_private_and_empty() {
        for (base, org, endpoint, clone) in [
            (
                "",
                "",
                "https://api.github.com/user/repos",
                "https://github.com/test/my-project.git",
            ),
            (
                "https://enterprise.invalid",
                "team",
                "https://enterprise.invalid/api/v3/orgs/team/repos",
                "https://enterprise.invalid/team/my-project.git",
            ),
        ] {
            assert_eq!(
                create_with(
                    &config(GitProvider::GitHub, base, org),
                    Some(TOKEN),
                    |provider, _, url, auth, body| {
                        assert_eq!(provider, GitProvider::GitHub);
                        assert_eq!(url.as_str(), endpoint);
                        assert_eq!(auth, ("Authorization", "Bearer fixture-token"));
                        assert_eq!(
                            body.unwrap(),
                            json!({"name": "my-project", "private": true, "auto_init": false})
                        );
                        Ok(json!({"clone_url": clone, "private": true}))
                    }
                )
                .unwrap(),
                clone
            );
        }
    }

    #[test]
    fn gitlab_uses_exact_encoded_namespace_lookup_and_private_project_creation() {
        let config = config(GitProvider::GitLab, "", "parent/child");
        let clone = "https://gitlab.com/parent/child/my-project.git";
        let mut calls = 0;
        let url = create_with(&config, Some(TOKEN), |provider, _, url, auth, body| {
            calls += 1;
            assert_eq!(provider, GitProvider::GitLab);
            assert_eq!(auth, ("PRIVATE-TOKEN", TOKEN));
            if let Some(body) = body {
                assert_eq!(calls, 2);
                assert_eq!(url.as_str(), "https://gitlab.com/api/v4/projects");
                assert_eq!(
                    body,
                    json!({
                        "name": "my-project", "path": "my-project", "visibility": "private",
                        "initialize_with_readme": false, "namespace_id": 41
                    })
                );
                Ok(json!({"http_url_to_repo": clone, "visibility": "private"}))
            } else {
                assert_eq!(calls, 1);
                assert_eq!(
                    url.as_str(),
                    "https://gitlab.com/api/v4/namespaces/parent%2Fchild"
                );
                Ok(json!({"id": 41}))
            }
        })
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(url, clone);
    }

    #[test]
    fn gitea_and_forgejo_use_own_subpath_and_support_personal_or_org() {
        for provider in [GitProvider::Gitea, GitProvider::Forgejo] {
            for (org, endpoint) in [("", "user/repos"), ("team", "orgs/team/repos")] {
                let config = config(provider, "https://forge.invalid/code/", org);
                let result = create_with(&config, Some(TOKEN), |kind, _, url, auth, body| {
                    assert_eq!(kind, provider);
                    assert_eq!(
                        url.as_str(),
                        format!("https://forge.invalid/code/api/v1/{endpoint}")
                    );
                    assert_eq!(auth, ("Authorization", "token fixture-token"));
                    assert_eq!(
                        body.unwrap(),
                        json!({"name": "my-project", "private": true, "auto_init": false})
                    );
                    Ok(json!({
                        "clone_url": "https://forge.invalid/code/team/my-project.git", "private": true
                    }))
                })
                .unwrap();
                assert_eq!(result, "https://forge.invalid/code/team/my-project.git");
            }
        }
    }

    #[test]
    fn incomplete_settings_can_save_but_credentials_and_dangerous_urls_cannot() {
        let blank = GitConfig::default();
        blank.validate_for_save().unwrap();
        let incomplete = GitConfig {
            provider: GitProvider::Forgejo,
            ..blank.clone()
        };
        incomplete.validate_for_save().unwrap();
        for contents in [
            "https://secret@example.invalid/path",
            "https://@example.invalid/path",
            "https://example.invalid/path?token=secret",
            "https://example.invalid/path#secret",
            "https:\\\\example.invalid\\path",
            "ext::program /path",
            "file:///path",
            "https://example.invalid/path\n",
            "ssh://credential@example.invalid/path",
            "ssh://git:credential@example.invalid/path",
            "credential@example.invalid:path",
        ] {
            let config = GitConfig {
                remote_url: Some(contents.into()),
                ..blank.clone()
            };
            assert!(config.validate_for_save().is_err(), "{contents:?}");
        }
        for remote in [
            EXISTING,
            "git@example.invalid:repo",
            "ssh://git@example.invalid:2222/repo",
        ] {
            validate_remote_url(remote).unwrap();
        }
        let encoded = serde_json::to_value(GitConfig {
            token_env: Some("PROJECT_GIT_TOKEN".into()),
            ..blank
        })
        .unwrap();
        assert_eq!(encoded["token_env"], "PROJECT_GIT_TOKEN");
        assert!(encoded.get("token").is_none());
    }

    #[test]
    fn invalid_inputs_are_rejected_before_requests_and_explicit_tokens_win() {
        let mut config = config(GitProvider::GitHub, "", "");
        let unexpected = |_, _, _: &Url, _: (&str, &str), _| panic!("sent a request");
        assert!(matches!(
            create_with(&config, None, unexpected),
            Err(GitError::MissingToken)
        ));
        config.token_env = Some("ARCANA_STUDIO_GIT_TEST_NONEXISTENT_ENV".into());
        assert!(matches!(
            create_with(&config, None, unexpected),
            Err(GitError::TokenEnvironment)
        ));
        assert!(matches!(
            create_with(&config, Some("bad token"), unexpected),
            Err(GitError::Invalid(_))
        ));
        assert!(create_with(&config, Some(TOKEN), |_, _, _, auth, _| {
            assert_eq!(auth.1, "Bearer fixture-token");
            Ok(json!({"clone_url": "https://github.com/team/my-project.git", "private": true}))
        })
        .is_ok());
        config.base_url = "http://forge.invalid".into();
        assert!(matches!(
            create_with(&config, Some(TOKEN), unexpected),
            Err(GitError::Invalid(_))
        ));
    }

    #[test]
    fn unexpected_response_does_not_expose_secrets_or_claim_success() {
        let config = config(GitProvider::Forgejo, "https://forge.invalid", "");
        for response in [
            json!({"private": false, "clone_url": "https://forge.invalid/test/repo"}),
            json!({"private": true, "clone_url": "http://forge.invalid/test/repo"}),
            json!({"private": true, "clone_url": "https://other.invalid/test/repo"}),
            json!({"private": true, "clone_url": "https://fixture-token@forge.invalid/test/repo"}),
        ] {
            let error = create_with(&config, Some(TOKEN), |_, _, _, _, _| Ok(response.clone()))
                .unwrap_err();
            assert!(matches!(error, GitError::Response { .. }));
            assert!(!error.to_string().contains(TOKEN));
        }
    }

    #[test]
    fn ureq_sends_json_to_local_fixture_and_does_not_follow_redirects() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut headers = String::new();
            let content_length = loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                headers.push_str(&line);
                if line == "\r\n" {
                    break headers
                        .lines()
                        .find_map(|line| {
                            let (key, value) = line.split_once(':')?;
                            key.eq_ignore_ascii_case("Content-Length")
                                .then(|| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap();
                }
            };
            let mut body = vec![0; content_length];
            reader.read_exact(&mut body).unwrap();
            let headers = headers.to_ascii_lowercase();
            assert!(headers.starts_with("post /api/v4/projects http/1.1\r\n"));
            assert!(headers.contains("private-token: fixture-token\r\n"));
            assert!(headers.contains("content-type: application/json\r\n"));
            assert_eq!(
                serde_json::from_slice::<Value>(&body).unwrap(),
                json!({"visibility": "private"})
            );
            write!(socket, "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{addr}/redirect\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let error = request_json(
            &http_agent(false),
            GitProvider::GitLab,
            "repository creation",
            &Url::parse(&format!("http://{addr}/api/v4/projects")).unwrap(),
            ("PRIVATE-TOKEN", TOKEN),
            Some(json!({"visibility": "private"})),
        )
        .unwrap_err();
        server.join().unwrap();
        assert!(matches!(error, GitError::Http { status: 307, .. }));
        assert!(!error.to_string().contains(TOKEN));
    }

    #[test]
    fn attach_initializes_only_the_project_and_never_stages_commits_or_connects() {
        let project = tempfile::tempdir().unwrap();
        fs::write(project.path().join("scene"), "preserve this").unwrap();
        let mut config = GitConfig::default();
        assert_eq!(
            attach_remote(project.path(), &config).unwrap(),
            GitAttachment {
                initialized: true,
                remote_added: false
            }
        );
        let repo = Repository::open(project.path()).unwrap();
        assert!(repo.is_empty().unwrap());
        assert!(repo.index().unwrap().is_empty());
        config.remote_url = Some(EXISTING.into());
        assert_eq!(
            attach_remote(project.path(), &config).unwrap(),
            GitAttachment {
                initialized: false,
                remote_added: true
            }
        );
        assert_eq!(
            attach_remote(project.path(), &config).unwrap(),
            GitAttachment {
                initialized: false,
                remote_added: false
            }
        );
        config.remote_url = Some("git@example.invalid:team/other.git".into());
        assert!(matches!(
            attach_remote(project.path(), &config),
            Err(GitError::RemoteConflict)
        ));
        assert_eq!(repo.find_remote("origin").unwrap().url().unwrap(), EXISTING);
        assert!(repo.is_empty().unwrap());
        assert!(repo.index().unwrap().is_empty());
        assert_eq!(
            fs::read_to_string(project.path().join("scene")).unwrap(),
            "preserve this"
        );
    }

    #[test]
    fn attach_rejects_nested_paths_bare_repos_and_external_config() {
        let sandbox = tempfile::tempdir().unwrap();
        let root = sandbox.path().join("project");
        let repo = Repository::init(&root).unwrap();
        let nested = root.join("nested");
        fs::create_dir(&nested).unwrap();
        let config = GitConfig {
            remote_url: Some(EXISTING.into()),
            ..GitConfig::default()
        };
        assert!(matches!(
            attach_remote(&nested, &config),
            Err(GitError::WorktreeRoot)
        ));
        assert!(!nested.join(".git").exists());
        assert!(repo.remotes().unwrap().is_empty());

        let bare = sandbox.path().join("bare.git");
        Repository::init_bare(&bare).unwrap();
        assert!(matches!(
            attach_remote(&bare, &config),
            Err(GitError::WorktreeRoot)
        ));

        let invalid_root = sandbox.path().join("invalid");
        fs::create_dir(&invalid_root).unwrap();
        fs::write(invalid_root.join(".git"), "not Git metadata").unwrap();
        assert!(attach_remote(&invalid_root, &config).is_err());
        assert_eq!(
            fs::read_to_string(invalid_root.join(".git")).unwrap(),
            "not Git metadata"
        );

        let outside = sandbox.path().join("outside");
        fs::create_dir(&outside).unwrap();
        let git_dir = outside.join("metadata");
        let mut options = RepositoryInitOptions::new();
        options.workdir_path(&outside).unwrap();
        let repo = Repository::init_opts(&git_dir, &options).unwrap();
        assert!(matches!(
            attach_remote(&outside, &config),
            Err(GitError::ExternalConfig)
        ));
        assert!(repo.remotes().unwrap().is_empty());
    }
}

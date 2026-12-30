//! Shared connection settings resolution for the CLI and desktop front ends.
//!
//! Precedence follows the documented client contract: explicit overrides first,
//! then environment variables, then settings files (`P4CONFIG` over `P4ENVIRO`),
//! then defaults. Both `FCC*` and `P4*` spellings are accepted (`FCC*` wins).
//!
//! Desktop front ends use [`ResolvedConnection::resolve_ticket_only`] and
//! [`ResolvedConnection::into_read_only_config`]: saved passwords
//! (`P4PASSWD`/`FCCPASSWD`) are never loaded, `--insecure` is never enabled, and
//! the local working directory is empty so server-initiated workspace file
//! operations are refused.

use crate::charset::Charset;
use crate::config;
use crate::net::{self, ProxyConfig, ServerAddr, TicketStoreMode};
use crate::session::Config;
use crate::utils::IgnoreRules;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Default server address when neither an override nor configuration sets one.
pub const DEFAULT_PORT: &str = "localhost:1666";

/// Explicit overrides that outrank environment variables and settings files.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ConnectionOverrides {
    pub port: Option<String>,
    pub user: Option<String>,
    pub client: Option<String>,
    pub host: Option<String>,
    pub password: Option<String>,
    pub insecure: bool,
    pub ca_file: Option<String>,
    pub proxy: Option<String>,
    pub ticket_store: Option<String>,
    pub charset: Option<Charset>,
    pub command_charset: Option<Charset>,
}

/// Validated connection settings shared by the CLI and desktop front ends.
///
/// `port` stays unparsed until [`Self::server_addr`],
/// [`Self::into_session_config`] or [`Self::into_read_only_config`] so local
/// utilities such as `fcc set` and `fcc tickets` still work when `P4PORT` is
/// malformed.
#[derive(Clone, PartialEq, Eq)]
pub struct ResolvedConnection {
    pub port: String,
    pub user: String,
    pub client: String,
    pub host: String,
    pub insecure: bool,
    pub ca_file: Option<PathBuf>,
    pub password: Option<String>,
    pub tickets: PathBuf,
    pub ticket_store: TicketStoreMode,
    pub trust: PathBuf,
    pub proxy: Option<ProxyConfig>,
    pub charset: Charset,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CredentialPolicy {
    AllowPassword,
    TicketOnly,
}

impl ResolvedConnection {
    /// Resolve connection settings for the CLI, applying explicit command-line
    /// overrides over the environment, settings files and defaults.
    pub fn resolve_cli(
        settings: &BTreeMap<String, String>,
        overrides: &ConnectionOverrides,
    ) -> Result<Self, String> {
        let get_env = |key: &str| std::env::var(key).ok();
        Self::resolve_with_env(
            settings,
            overrides,
            CredentialPolicy::AllowPassword,
            &get_env,
            net::tickets_path,
            net::trust_path,
        )
    }

    /// Resolve connection settings for a strict ticket-only desktop consumer.
    ///
    /// `P4PASSWD`/`FCCPASSWD` is never read from either the environment or
    /// settings files, and certificate verification cannot be disabled.
    pub fn resolve_ticket_only(settings: &BTreeMap<String, String>) -> Result<Self, String> {
        let overrides = ConnectionOverrides::default();
        let get_env = |key: &str| std::env::var(key).ok();
        Self::resolve_with_env(
            settings,
            &overrides,
            CredentialPolicy::TicketOnly,
            &get_env,
            net::tickets_path,
            net::trust_path,
        )
    }

    fn resolve_with_env(
        settings: &BTreeMap<String, String>,
        overrides: &ConnectionOverrides,
        policy: CredentialPolicy,
        get_env: &dyn Fn(&str) -> Option<String>,
        default_tickets: impl FnOnce() -> PathBuf,
        default_trust: impl FnOnce() -> PathBuf,
    ) -> Result<Self, String> {
        let lookup = |name: &str| config::resolve_with(name, settings, get_env);

        // Character-set names are bounded to UTF-8 and ISO-8859-1. Validate
        // every configured spelling even when an override supplies one, then
        // pick one value for the connection marker.
        let configured_charset = lookup("P4CHARSET")
            .map(|value| validate_charset_value("P4CHARSET", &value))
            .transpose()?;
        let configured_command_charset = lookup("P4COMMANDCHARSET")
            .map(|value| validate_charset_value("P4COMMANDCHARSET", &value))
            .transpose()?;
        let charset = overrides
            .charset
            .or(overrides.command_charset)
            .or(configured_charset)
            .or(configured_command_charset)
            .unwrap_or_default();

        let port = overrides
            .port
            .clone()
            .or_else(|| lookup("P4PORT"))
            .unwrap_or_else(|| DEFAULT_PORT.to_string());
        let user = overrides
            .user
            .clone()
            .or_else(|| lookup("P4USER"))
            .unwrap_or_else(|| default_user_with(|key| get_env(key)));
        let client = overrides
            .client
            .clone()
            .or_else(|| lookup("P4CLIENT"))
            .unwrap_or_else(net::hostname);
        let host = resolve_host(overrides.host.clone(), lookup("P4HOST"))?;

        let (password, insecure) = match policy {
            CredentialPolicy::AllowPassword => (
                overrides.password.clone().or_else(|| lookup("P4PASSWD")),
                overrides.insecure,
            ),
            CredentialPolicy::TicketOnly => (None, false),
        };

        let tickets = lookup("P4TICKETS")
            .or_else(|| lookup("FORCECRAFT_TICKETS"))
            .map(PathBuf::from)
            .unwrap_or_else(default_tickets);
        let ticket_store = overrides
            .ticket_store
            .clone()
            .or_else(|| lookup("FORCECRAFT_TICKET_STORE"))
            .map(|value| TicketStoreMode::parse(&value))
            .transpose()?
            .unwrap_or_default();
        let trust = lookup("FORCECRAFT_TRUST")
            .or_else(|| lookup("P4TRUST"))
            .map(PathBuf::from)
            .unwrap_or_else(default_trust);
        let ca_file = overrides
            .ca_file
            .clone()
            .or_else(|| lookup("FORCECRAFT_CA_FILE"))
            .map(PathBuf::from);
        if ca_file.is_some() && insecure {
            return Err(
                "--insecure cannot be combined with a CA file; choose certificate pinning or \
                 CA-chain validation, not both"
                    .to_string(),
            );
        }
        let proxy = overrides
            .proxy
            .clone()
            .or_else(|| lookup("FORCECRAFT_PROXY"))
            .map(|value| ProxyConfig::parse_optional(&value))
            .transpose()?
            .flatten();

        Ok(Self {
            port,
            user,
            client,
            host,
            insecure,
            ca_file,
            password,
            tickets,
            ticket_store,
            trust,
            proxy,
            charset,
        })
    }

    /// Parse the resolved server address.
    pub fn server_addr(&self) -> Result<ServerAddr, String> {
        ServerAddr::parse(&self.port)
    }

    /// Build a session [`Config`] for a caller that supplies its working
    /// directory and ignore rules (such as the CLI).
    pub fn into_session_config(
        self,
        cwd: String,
        verbose: bool,
        ignore_rules: IgnoreRules,
    ) -> Result<Config, String> {
        let addr = self.server_addr()?;
        Ok(Config {
            addr,
            user: self.user,
            client: self.client,
            cwd,
            host: self.host,
            insecure: self.insecure,
            ca_file: self.ca_file,
            password: self.password,
            input_spec: None,
            verbose,
            tickets: self.tickets,
            ticket_store: self.ticket_store,
            trust: self.trust,
            print_output: None,
            print_range: None,
            ignore_rules,
            charset: self.charset,
        })
    }

    /// Build a strict ticket-only, read-only session [`Config`] for desktop
    /// views.
    ///
    /// `cwd` is empty so every server-requested local file operation is
    /// refused, `insecure` is forced off, and `password` is always `None`.
    pub fn into_read_only_config(self) -> Result<Config, String> {
        self.into_read_only_config_with_proxy().map(|(cfg, _)| cfg)
    }

    /// Build a strict ticket-only, read-only session [`Config`] alongside the
    /// resolved optional [`ProxyConfig`] for desktop views.
    ///
    /// `cwd` is empty so every server-requested local file operation is
    /// refused, `insecure` is forced off, and `password` is always `None`.
    pub fn into_read_only_config_with_proxy(self) -> Result<(Config, Option<ProxyConfig>), String> {
        let addr = self.server_addr()?;
        let proxy = self.proxy;
        Ok((
            Config {
                addr,
                user: self.user,
                client: self.client,
                // The session confines every server-requested local file operation
                // to `cwd`. An empty root resolves to nothing, so all of them are
                // refused.
                cwd: String::new(),
                host: self.host,
                insecure: false,
                ca_file: self.ca_file,
                password: None,
                input_spec: None,
                verbose: false,
                tickets: self.tickets,
                ticket_store: self.ticket_store,
                trust: self.trust,
                print_output: None,
                print_range: None,
                ignore_rules: IgnoreRules::empty(""),
                charset: self.charset,
            },
            proxy,
        ))
    }
}

/// Default user name taken from the OS account environment.
pub fn default_user() -> String {
    default_user_with(|key| std::env::var(key).ok())
}

fn default_user_with(mut get_env: impl FnMut(&str) -> Option<String>) -> String {
    get_env("USER")
        .or_else(|| get_env("USERNAME"))
        .unwrap_or_else(|| "unknown".to_string())
}

/// A host name is reported to the server as one frame value. It must be
/// present, free of whitespace and free of control bytes so the greeting and
/// command frames cannot be split or made ambiguous.
pub fn validate_host_value(source: &str, value: &str) -> Result<(), String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{source} needs a non-empty host name"));
    }
    if trimmed.len() != value.len() || value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!(
            "{source} '{value}' is not a single host name; remove spaces and control \
             characters"
        ));
    }
    Ok(())
}

/// Resolve the reported host with the same precedence as the other identity
/// settings: explicit option, configured value, then the machine host name.
pub fn resolve_host(
    command_line: Option<String>,
    configured: Option<String>,
) -> Result<String, String> {
    if let Some(host) = command_line {
        validate_host_value("-H", &host)?;
        return Ok(host);
    }
    if let Some(host) = configured {
        validate_host_value("P4HOST", &host)?;
        return Ok(host);
    }
    Ok(net::hostname())
}

/// Refuse a charset setting outside the supported set. The same sentence
/// serves `-C`, `-Q`, `P4CHARSET` and `P4COMMANDCHARSET` so the failure is
/// testable and never varies by entry point.
pub fn unsupported_charset(source: &str, value: &str) -> String {
    format!(
        "{source} '{value}' is not supported: supported character sets are \
         UTF-8 (utf8) and ISO-8859-1 (iso8859-1, latin1); other encodings are \
         refused (#676)."
    )
}

/// Accept the supported names and reject everything else without a fallback.
pub fn validate_charset_value(source: &str, value: &str) -> Result<Charset, String> {
    if value.trim().is_empty() {
        return Err(format!(
            "{source} needs a character-set name; supported values are UTF-8 \
             (utf8) and ISO-8859-1 (iso8859-1, latin1) (#676)"
        ));
    }
    Charset::parse(value).ok_or_else(|| unsupported_charset(source, value.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::ProxyKind;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    fn resolve_with(
        settings: &BTreeMap<String, String>,
        env: &BTreeMap<String, String>,
        overrides: &ConnectionOverrides,
        policy: CredentialPolicy,
    ) -> Result<ResolvedConnection, String> {
        let get_env = |key: &str| env.get(key).cloned();
        ResolvedConnection::resolve_with_env(
            settings,
            overrides,
            policy,
            &get_env,
            || PathBuf::from("/default/tickets"),
            || PathBuf::from("/default/trust"),
        )
    }

    #[test]
    fn cli_precedence_is_overrides_over_env_over_files_over_defaults() {
        let settings = map(&[
            ("P4PORT", "file-p4:1666"),
            ("FCCPORT", "file-fcc:1666"),
            ("P4USER", "file-user"),
            ("P4CLIENT", "file-client"),
            ("P4HOST", "file-host"),
            ("P4PASSWD", "file-pass"),
            ("P4TICKETS", "/file/p4-tickets"),
            ("FORCECRAFT_TICKETS", "/file/fc-tickets"),
            ("P4TRUST", "/file/p4-trust"),
            ("FORCECRAFT_TRUST", "/file/fc-trust"),
            ("FORCECRAFT_TICKET_STORE", "keyring"),
            ("FORCECRAFT_CA_FILE", "/file/ca.pem"),
            ("FORCECRAFT_PROXY", "http://file-proxy:8080"),
            ("P4CHARSET", "iso8859-1"),
        ]);
        let env = map(&[
            ("P4PORT", "env-p4:1666"),
            ("FCCPORT", "env-fcc:1666"),
            ("P4USER", "env-user"),
            ("P4PASSWD", "env-p4-pass"),
            ("FCCPASSWD", "env-fcc-pass"),
            ("FORCECRAFT_PROXY", "socks5://env-proxy:1080"),
        ]);

        // Environment outranks files, and FCC* outranks P4*.
        let from_env = resolve_with(
            &settings,
            &env,
            &ConnectionOverrides::default(),
            CredentialPolicy::AllowPassword,
        )
        .unwrap();
        assert_eq!(from_env.port, "env-fcc:1666");
        assert_eq!(from_env.user, "env-user");
        assert_eq!(from_env.client, "file-client");
        assert_eq!(from_env.host, "file-host");
        assert_eq!(from_env.password.as_deref(), Some("env-fcc-pass"));
        assert_eq!(from_env.tickets, PathBuf::from("/file/p4-tickets"));
        assert_eq!(from_env.trust, PathBuf::from("/file/fc-trust"));
        assert_eq!(from_env.ticket_store, TicketStoreMode::Keyring);
        assert_eq!(from_env.ca_file, Some(PathBuf::from("/file/ca.pem")));
        assert_eq!(
            from_env.proxy,
            Some(ProxyConfig {
                kind: ProxyKind::Socks5,
                host: "env-proxy".into(),
                port: 1080,
            })
        );
        assert_eq!(from_env.charset, Charset::Iso8859_1);

        // Explicit CLI overrides outrank both environment and files.
        let overrides = ConnectionOverrides {
            port: Some("ssl:cli.example:1666".into()),
            user: Some("cli-user".into()),
            client: Some("cli-client".into()),
            host: Some("cli-host".into()),
            password: Some("cli-pass".into()),
            insecure: false,
            ca_file: Some("/cli/ca.pem".into()),
            proxy: Some("none".into()),
            ticket_store: Some("file".into()),
            charset: Some(Charset::Utf8),
            command_charset: Some(Charset::Iso8859_1),
        };
        let from_cli =
            resolve_with(&settings, &env, &overrides, CredentialPolicy::AllowPassword).unwrap();
        assert_eq!(from_cli.port, "ssl:cli.example:1666");
        assert_eq!(from_cli.user, "cli-user");
        assert_eq!(from_cli.client, "cli-client");
        assert_eq!(from_cli.host, "cli-host");
        assert_eq!(from_cli.password.as_deref(), Some("cli-pass"));
        assert_eq!(from_cli.ca_file, Some(PathBuf::from("/cli/ca.pem")));
        assert_eq!(from_cli.proxy, None);
        assert_eq!(from_cli.ticket_store, TicketStoreMode::File);
        assert_eq!(from_cli.charset, Charset::Utf8);
    }

    #[test]
    fn cli_rejects_insecure_combined_with_ca_file() {
        let settings = map(&[("FORCECRAFT_CA_FILE", "/etc/fc/ca.pem")]);
        let overrides = ConnectionOverrides {
            insecure: true,
            ..Default::default()
        };
        let error = resolve_with(
            &settings,
            &BTreeMap::new(),
            &overrides,
            CredentialPolicy::AllowPassword,
        )
        .err()
        .expect("invalid connection settings must fail");
        assert!(
            error.contains("cannot be combined with a CA file"),
            "{error}"
        );
    }

    #[test]
    fn ticket_only_never_loads_passwords_and_builds_read_only_config() {
        let settings = map(&[
            ("P4PORT", "ssl:depot.example:1666"),
            ("P4USER", "alice"),
            ("P4CLIENT", "ws-main"),
            ("P4HOST", "workstation"),
            ("P4PASSWD", "file-secret"),
            ("FCCPASSWD", "fcc-file-secret"),
            ("FORCECRAFT_CA_FILE", "/etc/fc/ca.pem"),
            ("FORCECRAFT_TICKET_STORE", "keyring"),
            ("P4TICKETS", "/tmp/tickets"),
            ("FORCECRAFT_TRUST", "/tmp/trust"),
            ("FORCECRAFT_PROXY", "off"),
            ("P4CHARSET", "utf8"),
        ]);
        let env = map(&[("P4PASSWD", "env-secret"), ("FCCPASSWD", "fcc-env-secret")]);

        let resolved = resolve_with(
            &settings,
            &env,
            &ConnectionOverrides {
                password: Some("ignored-override".into()),
                insecure: true,
                ..Default::default()
            },
            CredentialPolicy::TicketOnly,
        )
        .unwrap();
        assert_eq!(resolved.password, None);
        assert!(!resolved.insecure);
        assert_eq!(resolved.proxy, None);

        let cfg = resolved.into_read_only_config().unwrap();
        assert_eq!(cfg.addr.key(), "depot.example:1666");
        assert!(cfg.addr.tls);
        assert_eq!(cfg.user, "alice");
        assert_eq!(cfg.client, "ws-main");
        assert_eq!(cfg.host, "workstation");
        assert_eq!(cfg.password, None);
        assert!(!cfg.insecure);
        assert!(cfg.cwd.is_empty());
        assert_eq!(cfg.ca_file, Some(PathBuf::from("/etc/fc/ca.pem")));
        assert_eq!(cfg.ticket_store, TicketStoreMode::Keyring);
        assert_eq!(cfg.tickets, PathBuf::from("/tmp/tickets"));
        assert_eq!(cfg.trust, PathBuf::from("/tmp/trust"));
        assert_eq!(cfg.charset, Charset::Utf8);
    }

    #[test]
    fn into_read_only_config_drops_password_and_insecure_even_if_mutated() {
        let mut resolved = resolve_with(
            &map(&[("P4PASSWD", "secret")]),
            &BTreeMap::new(),
            &ConnectionOverrides {
                insecure: true,
                ..Default::default()
            },
            CredentialPolicy::AllowPassword,
        )
        .unwrap();
        assert_eq!(resolved.password.as_deref(), Some("secret"));
        assert!(resolved.insecure);
        resolved.port = "127.0.0.1:1666".into();

        let cfg = resolved.into_read_only_config().unwrap();
        assert_eq!(cfg.password, None);
        assert!(!cfg.insecure);
        assert!(cfg.cwd.is_empty());
    }

    #[test]
    fn into_read_only_config_with_proxy_preserves_proxy_and_strips_secrets() {
        let env = map(&[("P4PASSWD", "env-secret"), ("FCCPASSWD", "fcc-env-secret")]);
        let resolved = resolve_with(
            &map(&[
                ("P4PORT", "ssl:depot.example:1666"),
                ("P4PASSWD", "file-secret"),
                ("FORCECRAFT_PROXY", "http://127.0.0.1:8080"),
            ]),
            &env,
            &ConnectionOverrides {
                password: Some("override-secret".into()),
                insecure: true,
                ..Default::default()
            },
            CredentialPolicy::TicketOnly,
        )
        .unwrap();
        let (cfg, proxy) = resolved.into_read_only_config_with_proxy().unwrap();
        assert_eq!(
            proxy,
            Some(ProxyConfig {
                kind: ProxyKind::HttpConnect,
                host: "127.0.0.1".into(),
                port: 8080,
            })
        );
        assert_eq!(cfg.password, None);
        assert!(!cfg.insecure);
        assert!(cfg.cwd.is_empty());
        assert!(cfg.addr.tls);

        let socks = resolve_with(
            &map(&[("FORCECRAFT_PROXY", "socks5://127.0.0.1:1080")]),
            &BTreeMap::new(),
            &ConnectionOverrides::default(),
            CredentialPolicy::TicketOnly,
        )
        .unwrap();
        let (_, proxy) = socks.into_read_only_config_with_proxy().unwrap();
        assert_eq!(
            proxy,
            Some(ProxyConfig {
                kind: ProxyKind::Socks5,
                host: "127.0.0.1".into(),
                port: 1080,
            })
        );

        let disabled = resolve_with(
            &map(&[("FORCECRAFT_PROXY", "none")]),
            &BTreeMap::new(),
            &ConnectionOverrides::default(),
            CredentialPolicy::TicketOnly,
        )
        .unwrap();
        let (_, proxy) = disabled.into_read_only_config_with_proxy().unwrap();
        assert_eq!(proxy, None);

        let bad_proxy = resolve_with(
            &map(&[("FORCECRAFT_PROXY", "https://127.0.0.1:8443")]),
            &BTreeMap::new(),
            &ConnectionOverrides::default(),
            CredentialPolicy::TicketOnly,
        )
        .err()
        .expect("unsupported proxy scheme must fail closed");
        assert!(bad_proxy.contains("unsupported proxy scheme"), "{bad_proxy}");

        // Even a mutated AllowPassword resolution drops password and insecure.
        let mut mutated = resolve_with(
            &map(&[
                ("P4PASSWD", "secret"),
                ("FORCECRAFT_PROXY", "127.0.0.1:3128"),
            ]),
            &BTreeMap::new(),
            &ConnectionOverrides {
                insecure: true,
                ..Default::default()
            },
            CredentialPolicy::AllowPassword,
        )
        .unwrap();
        mutated.port = "127.0.0.1:1666".into();
        let (cfg, proxy) = mutated.into_read_only_config_with_proxy().unwrap();
        assert_eq!(cfg.password, None);
        assert!(!cfg.insecure);
        assert!(cfg.cwd.is_empty());
        assert_eq!(
            proxy,
            Some(ProxyConfig {
                kind: ProxyKind::HttpConnect,
                host: "127.0.0.1".into(),
                port: 3128,
            })
        );
    }

    #[test]
    fn defaults_and_validation_apply_consistently() {
        let defaults = resolve_with(
            &BTreeMap::new(),
            &map(&[("USERNAME", "win-user")]),
            &ConnectionOverrides::default(),
            CredentialPolicy::TicketOnly,
        )
        .unwrap();
        assert_eq!(defaults.port, DEFAULT_PORT);
        assert_eq!(defaults.user, "win-user");
        assert_eq!(defaults.client, net::hostname());
        assert_eq!(defaults.host, net::hostname());
        assert_eq!(defaults.tickets, PathBuf::from("/default/tickets"));
        assert_eq!(defaults.trust, PathBuf::from("/default/trust"));
        assert_eq!(defaults.ticket_store, TicketStoreMode::File);
        assert_eq!(defaults.charset, Charset::Utf8);
        assert_eq!(defaults.proxy, None);

        // Configured charsets are validated even when an override is present.
        let bad_charset = resolve_with(
            &map(&[("P4COMMANDCHARSET", "cp1252")]),
            &BTreeMap::new(),
            &ConnectionOverrides {
                charset: Some(Charset::Utf8),
                ..Default::default()
            },
            CredentialPolicy::AllowPassword,
        )
        .err()
        .expect("invalid connection settings must fail");
        assert!(
            bad_charset.contains("P4COMMANDCHARSET 'cp1252'"),
            "{bad_charset}"
        );

        let bad_host = resolve_with(
            &map(&[("P4HOST", "bad host")]),
            &BTreeMap::new(),
            &ConnectionOverrides::default(),
            CredentialPolicy::TicketOnly,
        )
        .err()
        .expect("invalid connection settings must fail");
        assert!(bad_host.contains("P4HOST"), "{bad_host}");
    }

    #[test]
    fn process_env_ticket_only_ignores_real_password_env_vars() {
        let _guard = crate::config::tests::ENV_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let keys = [
            "P4PASSWD",
            "FCCPASSWD",
            "P4PORT",
            "FCCPORT",
            "FORCECRAFT_PROXY",
        ];
        let saved: Vec<(&str, Option<std::ffi::OsString>)> = keys
            .iter()
            .map(|key| (*key, std::env::var_os(key)))
            .collect();
        for key in keys {
            std::env::remove_var(key);
        }
        std::env::set_var("P4PASSWD", "env-password");
        std::env::set_var("FCCPASSWD", "fcc-env-password");
        std::env::set_var("P4PORT", "127.0.0.1:2666");

        let cli =
            ResolvedConnection::resolve_cli(&BTreeMap::new(), &ConnectionOverrides::default());
        let desktop = ResolvedConnection::resolve_ticket_only(&BTreeMap::new());

        for (key, value) in saved {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }

        let cli = cli.unwrap();
        let desktop = desktop.unwrap();
        assert_eq!(cli.password.as_deref(), Some("fcc-env-password"));
        assert_eq!(desktop.password, None);
        assert_eq!(desktop.port, "127.0.0.1:2666");
        assert!(!desktop.insecure);
    }
}

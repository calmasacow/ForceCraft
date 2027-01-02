//! Per-directory and per-installation settings.
//!
//! `P4CONFIG` names a file (normally `.p4config`). It is searched for from the
//! working directory upwards, and the first match supplies defaults.
//! `P4ENVIRO` names a single settings file (the Unix equivalent of the stored
//! `p4 set` values). Explicit command-line options and environment variables
//! take precedence over both.
//!
//! Every p4-style environment variable has an interchangeable `FCC` spelling
//! (`P4USER` / `FCCUSER`, `P4PORT` / `FCCPORT`, ...). The `FCC` form wins when
//! both are set; the reference-prefixed form remains a fallback for interoperability.

use crate::net::{home_file, ServerAddr};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Resolve a p4-style environment variable, preferring its `FCC` spelling.
///
/// `env_p4("P4USER")` reads `FCCUSER` first, then `P4USER`.
pub fn env_p4(name: &str) -> Option<String> {
    env_p4_with(name, |key| env::var(key).ok())
}

pub(crate) fn env_p4_with(
    name: &str,
    mut get_env: impl FnMut(&str) -> Option<String>,
) -> Option<String> {
    let suffix = name.strip_prefix("P4").unwrap_or(name);
    let fcc = format!("FCC{suffix}");
    for key in [fcc.as_str(), name] {
        if let Some(value) = get_env(key) {
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    None
}

/// Resolve one setting with the documented precedence: the environment first,
/// then the merged settings files (see [`load_settings`] for file order). The
/// `FCC` spelling wins over the matching `P4` spelling, and empty values do not
/// count as set.
pub fn resolve(name: &str, settings: &BTreeMap<String, String>) -> Option<String> {
    resolve_with(name, settings, |key| env::var(key).ok())
}

pub(crate) fn resolve_with(
    name: &str,
    settings: &BTreeMap<String, String>,
    get_env: impl FnMut(&str) -> Option<String>,
) -> Option<String> {
    let suffix = name.strip_prefix("P4").unwrap_or(name);
    let fcc = format!("FCC{suffix}");
    env_p4_with(name, get_env)
        .or_else(|| settings.get(&fcc).cloned())
        .or_else(|| settings.get(name).cloned())
        .filter(|value| !value.is_empty())
}

/// Read P4ENVIRO first, then the nearest P4CONFIG, so the nearer file wins.
pub fn load_settings(cwd: &Path) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    if let Some(path) = enviro_path() {
        read_settings(&path, &mut values);
    }
    if let Some(path) = config_path(cwd) {
        read_settings(&path, &mut values);
    }
    values
}

fn enviro_path() -> Option<PathBuf> {
    if let Some(path) = env_p4("P4ENVIRO") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    #[cfg(unix)]
    {
        if let Some(home) = env::var_os("HOME") {
            for name in [".fccenviro", ".p4enviro"] {
                let path = PathBuf::from(&home).join(name);
                if path.is_file() {
                    return Some(path);
                }
            }
        }
    }
    None
}

fn config_path(cwd: &Path) -> Option<PathBuf> {
    let named = env_p4("P4CONFIG");
    let names: Vec<String> = match &named {
        Some(name) => vec![name.clone()],
        None => vec![".fccconfig".to_string(), ".p4config".to_string()],
    };

    // An absolute P4CONFIG/FCCONFIG always names exactly one file.
    if let Some(name) = &named {
        let path = Path::new(name);
        if path.is_absolute() {
            return path.is_file().then(|| path.to_path_buf());
        }
    }

    let mut dir = if cwd.is_dir() {
        cwd.to_path_buf()
    } else {
        cwd.parent()?.to_path_buf()
    };
    loop {
        for name in &names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        if !dir.pop() {
            return None;
        }
    }
}

/// The folder a command may change files in although it runs in a folder below:
/// the one whose settings file names this workspace, and this server if it names
/// one. Only the nearest file counts, and only below the home folder, so nothing
/// a server says and no stray file further up can widen it (decision 0016).
pub fn workspace_above(cwd: &Path, client: &str, server: &ServerAddr) -> Option<PathBuf> {
    let file = config_path(cwd)?;
    let mut named = BTreeMap::new();
    read_settings(&file, &mut named);
    let named = |name| resolve_with(name, &named, |_| None);
    if named("P4CLIENT")? != client {
        return None;
    }
    if let Some(port) = named("P4PORT") {
        if ServerAddr::parse(&port).ok()? != *server {
            return None;
        }
    }
    let home = home_file("x").parent()?.canonicalize().ok()?;
    let folder = file.parent()?.canonicalize().ok()?;
    let inside = cwd.canonicalize().ok()?.starts_with(&folder);
    (inside && folder != home && folder.starts_with(&home)).then_some(folder)
}

fn read_settings(path: &Path, values: &mut BTreeMap<String, String>) {
    let Ok(text) = fs::read_to_string(path) else {
        return;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if !(key.starts_with("P4") || key.starts_with("FCC") || key.starts_with("FORCECRAFT_")) {
            continue;
        }
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
            .unwrap_or(value);
        values.insert(key.to_ascii_uppercase(), value.to_string());
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, MutexGuard};

    /// Process environment is global, so every test that reads or writes it
    /// takes this lock and restores the keys it touched.
    pub(crate) static ENV_LOCK: Mutex<()> = Mutex::new(());

    const ENV_KEYS: &[&str] = &[
        "HOME",
        "P4CONFIG",
        "FCCCONFIG",
        "P4ENVIRO",
        "FCCENVIRO",
        "P4PORT",
        "FCCPORT",
        "P4USER",
        "FCCUSER",
    ];

    /// Isolated environment and home directory for one test.
    struct EnvScope {
        _lock: MutexGuard<'static, ()>,
        saved: Vec<(String, Option<OsString>)>,
        home: TempDir,
    }

    impl EnvScope {
        fn new() -> Self {
            let lock = ENV_LOCK
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let saved = ENV_KEYS
                .iter()
                .map(|key| ((*key).to_string(), env::var_os(key)))
                .collect();
            for key in ENV_KEYS {
                env::remove_var(key);
            }
            // An empty home directory keeps the machine-wide fallbacks out of
            // tests that do not opt into them.
            let home = TempDir::new("home");
            env::set_var("HOME", home.path());
            Self {
                _lock: lock,
                saved,
                home,
            }
        }

        fn set(&self, key: &str, value: impl AsRef<std::ffi::OsStr>) {
            assert!(ENV_KEYS.contains(&key), "unmanaged environment key {key}");
            env::set_var(key, value);
        }

        fn unset(&self, key: &str) {
            assert!(ENV_KEYS.contains(&key), "unmanaged environment key {key}");
            env::remove_var(key);
        }

        fn home(&self) -> &Path {
            self.home.path()
        }
    }

    impl Drop for EnvScope {
        fn drop(&mut self) {
            for (key, value) in self.saved.drain(..) {
                match value {
                    Some(value) => env::set_var(&key, value),
                    None => env::remove_var(&key),
                }
            }
        }
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let nonce = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = env::temp_dir().join(format!(
                "fcc-config-{tag}-{}-{nonce}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn write(&self, relative: &str, text: &str) -> PathBuf {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&path, text).unwrap();
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn resolve_in(cwd: &Path, name: &str) -> Option<String> {
        resolve(name, &load_settings(cwd))
    }

    #[test]
    fn reads_assignment_lines_and_quotes() {
        let _env = EnvScope::new();
        let dir = TempDir::new("parse");
        let path = dir.write(
            ".p4config",
            "# comment\n; comment\nP4PORT=ssl:example:1666\nP4USER = \"alice\"\nP4PASSWD='secret'\nIGNORED=1\n",
        );
        let mut values = BTreeMap::new();
        read_settings(&path, &mut values);
        assert_eq!(values.get("P4PORT").unwrap(), "ssl:example:1666");
        assert_eq!(values.get("P4USER").unwrap(), "alice");
        assert_eq!(values.get("P4PASSWD").unwrap(), "secret");
        assert!(!values.contains_key("IGNORED"));
    }

    #[test]
    fn fcc_environment_spelling_wins_over_p4() {
        let env = EnvScope::new();
        env.set("P4PORT", "p4.example:1666");
        env.set("FCCPORT", "fcc.example:1666");
        assert_eq!(env_p4("P4PORT").as_deref(), Some("fcc.example:1666"));

        // An empty FCC value does not shadow the P4 fallback.
        env.set("FCCPORT", "");
        assert_eq!(env_p4("P4PORT").as_deref(), Some("p4.example:1666"));

        env.unset("FCCPORT");
        assert_eq!(env_p4("P4PORT").as_deref(), Some("p4.example:1666"));

        env.unset("P4PORT");
        assert_eq!(env_p4("P4PORT"), None);
    }

    #[test]
    fn environment_wins_over_directory_config() {
        let env = EnvScope::new();
        let dir = TempDir::new("env-vs-config");
        dir.write(
            ".p4config",
            "P4PORT=config.example:1666\nP4USER=config-user\nFCCPORT=fcc-config.example:1666\n",
        );
        env.set("P4PORT", "env.example:1666");
        env.set("FCCUSER", "fcc-env-user");

        let settings = load_settings(dir.path());
        // The environment outranks both spellings in the file.
        assert_eq!(
            resolve("P4PORT", &settings).as_deref(),
            Some("env.example:1666")
        );
        assert_eq!(resolve("P4USER", &settings).as_deref(), Some("fcc-env-user"));

        // With the environment removed, the file's FCC spelling wins.
        env.unset("P4PORT");
        assert_eq!(
            resolve("P4PORT", &settings).as_deref(),
            Some("fcc-config.example:1666")
        );
    }

    #[test]
    fn fcc_spelling_wins_inside_settings_file() {
        let _env = EnvScope::new();
        let dir = TempDir::new("file-spelling");
        dir.write(
            ".p4config",
            "P4USER=p4-user\nFCCUSER=fcc-user\nP4PORT=plain.example:1666\n",
        );
        let settings = load_settings(dir.path());
        assert_eq!(resolve("P4USER", &settings).as_deref(), Some("fcc-user"));
        assert_eq!(
            resolve("P4PORT", &settings).as_deref(),
            Some("plain.example:1666")
        );
    }

    #[test]
    fn discovery_walks_up_from_the_working_directory() {
        let _env = EnvScope::new();
        let root = TempDir::new("discover");
        root.write(".p4config", "P4PORT=root.example:1666\nP4USER=root-user\n");
        let nested = root.path().join("a/b");
        fs::create_dir_all(&nested).unwrap();

        let settings = load_settings(&nested);
        assert_eq!(
            resolve("P4PORT", &settings).as_deref(),
            Some("root.example:1666")
        );
        assert_eq!(resolve("P4USER", &settings).as_deref(), Some("root-user"));

        // The nearest file wins and stops the search; missing keys do not
        // fall through to files further up the tree.
        root.write("a/.fccconfig", "P4USER=near-user\n");
        let settings = load_settings(&nested);
        assert_eq!(resolve("P4USER", &settings).as_deref(), Some("near-user"));
        assert_eq!(resolve("P4PORT", &settings), None);
    }

    #[test]
    fn fccconfig_wins_over_p4config() {
        let env = EnvScope::new();
        let dir = TempDir::new("named-config");
        dir.write("p4.conf", "P4PORT=p4.example:1666\n");
        dir.write("fcc.conf", "P4PORT=fcc.example:1666\n");

        env.set("P4CONFIG", "p4.conf");
        assert_eq!(
            resolve_in(dir.path(), "P4PORT").as_deref(),
            Some("p4.example:1666")
        );

        env.set("FCCCONFIG", "fcc.conf");
        assert_eq!(
            resolve_in(dir.path(), "P4PORT").as_deref(),
            Some("fcc.example:1666")
        );
    }

    #[test]
    fn absolute_config_path_names_exactly_one_file() {
        let env = EnvScope::new();
        let dir = TempDir::new("absolute-config");
        let empty = TempDir::new("absolute-cwd");
        let config = dir.write("settings.conf", "P4USER=absolute-user\n");

        env.set("P4CONFIG", &config);
        assert_eq!(
            resolve_in(empty.path(), "P4USER").as_deref(),
            Some("absolute-user")
        );

        // A missing absolute path is not searched for by basename.
        env.set("P4CONFIG", dir.path().join("missing.conf"));
        assert_eq!(resolve_in(empty.path(), "P4USER"), None);
    }

    #[test]
    fn enviro_settings_load_below_directory_config() {
        let env = EnvScope::new();
        let dir = TempDir::new("enviro-precedence");
        let enviro = dir.write(
            "enviro.conf",
            "P4PORT=enviro.example:1666\nP4USER=enviro-user\n",
        );
        env.set("P4ENVIRO", &enviro);

        let work = dir.path().join("work");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join(".p4config"), "P4PORT=config.example:1666\n").unwrap();

        let settings = load_settings(&work);
        assert_eq!(
            resolve("P4PORT", &settings).as_deref(),
            Some("config.example:1666")
        );
        assert_eq!(resolve("P4USER", &settings).as_deref(), Some("enviro-user"));
    }

    #[test]
    fn fccenviro_wins_over_p4enviro() {
        let env = EnvScope::new();
        let dir = TempDir::new("enviro-alias");
        let p4 = dir.write("p4-enviro.conf", "P4USER=p4-user\n");
        let fcc = dir.write("fcc-enviro.conf", "P4USER=fcc-user\n");

        env.set("P4ENVIRO", &p4);
        assert_eq!(resolve_in(dir.path(), "P4USER").as_deref(), Some("p4-user"));

        env.set("FCCENVIRO", &fcc);
        assert_eq!(resolve_in(dir.path(), "P4USER").as_deref(), Some("fcc-user"));
    }

    #[cfg(unix)]
    #[test]
    fn home_enviro_file_is_a_fallback() {
        let env = EnvScope::new();
        fs::write(env.home().join(".p4enviro"), "P4USER=p4-home-user\n").unwrap();
        fs::write(env.home().join(".fccenviro"), "P4USER=fcc-home-user\n").unwrap();

        let cwd = TempDir::new("home-enviro-cwd");
        assert_eq!(
            resolve_in(cwd.path(), "P4USER").as_deref(),
            Some("fcc-home-user")
        );

        fs::remove_file(env.home().join(".fccenviro")).unwrap();
        assert_eq!(
            resolve_in(cwd.path(), "P4USER").as_deref(),
            Some("p4-home-user")
        );
    }

    #[test]
    fn malformed_config_is_ignored_deterministically() {
        let _env = EnvScope::new();
        let dir = TempDir::new("malformed");

        // Unparseable lines and unknown keys are skipped; known keys still load.
        let path = dir.write(
            ".p4config",
            "not a setting\n=empty-key\nP4PORT = \"ssl:example:1666\"\nP4USER\nUNRELATED=1\n; comment\n# comment\nFCCUSER='quoted'\n",
        );
        let mut values = BTreeMap::new();
        read_settings(&path, &mut values);
        assert_eq!(
            values.get("P4PORT").map(String::as_str),
            Some("ssl:example:1666")
        );
        assert_eq!(values.get("FCCUSER").map(String::as_str), Some("quoted"));
        assert!(!values.contains_key("UNRELATED"));
        assert_eq!(values.len(), 2);

        // A file that is not valid UTF-8 is ignored as a whole, not partially.
        let bad = dir.path().join("bad.conf");
        fs::write(&bad, b"P4PORT=before\xff\xfeafter\nP4USER=alice\n").unwrap();
        let mut values = BTreeMap::new();
        read_settings(&bad, &mut values);
        assert!(values.is_empty());

        // A missing file is ignored, never reported as an error.
        let mut values = BTreeMap::new();
        read_settings(&dir.path().join("missing.conf"), &mut values);
        assert!(values.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_config_file_is_ignored() {
        use std::os::unix::fs::PermissionsExt;

        let _env = EnvScope::new();
        let dir = TempDir::new("unreadable-config");
        let path = dir.write(".p4config", "P4PORT=secret.example:1666\n");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        let readable = fs::read_to_string(&path).is_ok();
        let settings = load_settings(dir.path());
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));

        // A privileged runner ignores the mode bits; nothing to verify then.
        if readable {
            return;
        }
        assert!(settings.is_empty());
    }

    #[test]
    fn empty_values_are_not_settings() {
        let env = EnvScope::new();
        let dir = TempDir::new("empty-values");
        dir.write(".p4config", "P4PORT=\nFCCPORT=\n");
        assert_eq!(resolve_in(dir.path(), "P4PORT"), None);

        env.set("P4PORT", "");
        assert_eq!(resolve_in(dir.path(), "P4PORT"), None);

        // An explicit empty FCC entry masks the legacy file value.
        dir.write(".p4config", "FCCPORT=\nP4PORT=fallback.example:1666\n");
        assert_eq!(resolve_in(dir.path(), "P4PORT"), None);
    }

    #[test]
    fn only_a_settings_file_of_this_workspace_below_home_widens_the_folder() {
        let scope = EnvScope::new();
        let server = ServerAddr::parse("one:1666").unwrap();
        let above = |cwd: &Path| workspace_above(cwd, "ws", &server);
        let home = scope.home().canonicalize().unwrap();
        let (root, deep) = (home.join("dev/ws"), home.join("dev/ws/a/b"));
        fs::create_dir_all(&deep).unwrap();
        let write = |folder: &Path, text: &str| fs::write(folder.join(".p4config"), text).unwrap();

        assert_eq!(above(&deep), None);
        // The home folder itself never counts.
        write(&home, "P4CLIENT=ws\n");
        assert_eq!(above(&deep), None);
        for (text, counts) in [
            ("P4CLIENT=ws\n", true),
            ("P4CLIENT=ws\nP4PORT=one:1666\n", true),
            ("FCCCLIENT=ws\nP4CLIENT=other\n", true),
            ("P4CLIENT=ws\nP4PORT=two:1666\n", false),
            ("P4CLIENT=ws\nP4PORT=ssl:one:1666\n", false),
            ("P4CLIENT=other\n", false),
            ("P4CLIENT=\n", false),
            ("P4PORT=one:1666\n", false),
        ] {
            write(&root, text);
            assert_eq!(above(&deep), counts.then(|| root.clone()), "{text}");
        }
        write(&root, "P4CLIENT=ws\n");
        // A nearer file that says nothing of it hides the one above.
        write(&root.join("a"), "P4USER=ann\n");
        assert_eq!(above(&deep), None);
        assert_eq!(above(&root), Some(root.clone()));
        fs::remove_file(root.join("a/.p4config")).unwrap();
        // One file by name, for a folder that is not below it.
        scope.set("P4CONFIG", root.join(".p4config"));
        assert_eq!(above(&deep), Some(root.clone()));
        assert_eq!(above(&home.join("dev")), None);
        scope.unset("P4CONFIG");
        // Outside the home folder.
        scope.set("HOME", root.join("a"));
        assert_eq!(above(&deep), None);
    }
}

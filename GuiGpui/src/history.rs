//! The connections the user chose to remember: server, user and workspace
//! names in one small owner-only file. Tickets, passwords, certificates and
//! TLS choices are never part of it.

use crate::shell::Connection;
use forcecraft_client::net::ServerAddr;
use forcecraft_client::session::Config;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::net::Ipv6Addr;
use std::path::Path;

const MAX_ENTRIES: usize = 32;
const MAX_HOST: usize = 253;
/// Holds `MAX_ENTRIES` of the longest names, escaped.
const MAX_FILE: u64 = 64 * 1024;

/// Applies `change` (`true` remembers, `false` forgets), if any, and returns
/// what is remembered now. Blocks on the disk: call it from a background thread.
///
/// A file that is not exactly what this module writes is reported and kept.
pub fn sync(
    path: &Path,
    startup: &Config,
    change: Option<(Connection, bool)>,
) -> Result<Vec<Connection>, String> {
    if !path.is_absolute() {
        return Err("No home directory to remember connections in".into());
    }
    let Some((item, keep)) = change else {
        return read(path, startup);
    };
    let failed = |e| format!("Cannot write {}: {e}", path.display());
    // Another window may be between reading and replacing the file.
    let lock = private()
        .create(true)
        .open(path.with_extension("lock"))
        .map_err(failed)?;
    lock.try_lock()
        .map_err(|e| format!("Cannot lock {}, try again: {e}", path.display()))?;

    let mut items = read(path, startup)?;
    items.retain(|known| *known != item);
    if keep {
        check(&item, startup)?;
        if items.len() == MAX_ENTRIES {
            return Err(format!(
                "Only {MAX_ENTRIES} connections fit. Forget one first"
            ));
        }
        items.push(item);
    }
    let rows: Vec<_> = items
        .iter()
        .map(|c| [&c.server, &c.user, &c.workspace])
        .collect();
    let data = serde_json::to_vec(&rows).map_err(|e| e.to_string())?;
    replace(path, &data)?;
    Ok(items)
}

/// Puts a file with this content in place of the old one, whole or not at all.
pub fn replace(path: &Path, data: &[u8]) -> Result<(), String> {
    let failed = |e| format!("Cannot write {}: {e}", path.display());
    // Only clean up a file this write created.
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = private().create_new(true).open(&temp).map_err(failed)?;
    let write = || {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    };
    write().map_err(|e| {
        let _ = fs::remove_file(&temp);
        failed(e)
    })
}

fn private() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

fn read(path: &Path, startup: &Config) -> Result<Vec<Connection>, String> {
    let failed = |e| format!("Cannot read {}: {e}", path.display());
    let invalid = || {
        format!(
            "{} is not a list of remembered connections; it was left unchanged",
            path.display()
        )
    };
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(failed(e)),
        // Opening a pipe could block; replacing a link would lose it.
        Ok(meta) if !meta.is_file() => return Err(invalid()),
        Ok(_) => {}
    }
    let mut data = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_FILE + 1).read_to_end(&mut data))
        .map_err(failed)?;
    if data.len() as u64 > MAX_FILE {
        return Err(invalid());
    }
    let rows: Vec<[String; 3]> = serde_json::from_slice(&data).map_err(|_| invalid())?;
    let items: Vec<_> = rows
        .into_iter()
        .map(|[server, user, workspace]| Connection {
            server,
            user,
            workspace,
        })
        .collect();
    if items.len() > MAX_ENTRIES || items.iter().any(|item| check(item, startup).is_err()) {
        return Err(invalid());
    }
    Ok(items)
}

/// Only what the window itself would write, and nothing shaped like a login.
///
/// This says nothing about whether the server may be used: `Connection::config`
/// decides that again, with this start's settings, on every load.
fn check(item: &Connection, startup: &Config) -> Result<(), String> {
    let addr = ServerAddr::parse(&item.server)?;
    let own = Config {
        addr: addr.clone(),
        ..startup.clone()
    };
    if Connection::of(&item.config(&own)?) != *item {
        return Err("Connection: not in the form this window writes".into());
    }
    let host = addr.host.as_str();
    let ip = host.split('%').next().unwrap_or_default();
    if host.len() > MAX_HOST
        || !host
            .chars()
            .all(|c| c.is_alphanumeric() || "-._:%".contains(c))
        || (host.contains(':') && ip.parse::<Ipv6Addr>().is_err())
    {
        return Err("Server: only a plain host and port can be remembered".into());
    }
    if item.user.contains(':') {
        return Err("User: a name with ':' cannot be remembered; it may hold a password".into());
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::query::tests::test_config;
    use std::path::PathBuf;

    /// An empty directory of its own, removed again at the end of the test.
    pub struct Dir(PathBuf);

    impl Dir {
        pub fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("fc-gpui-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }

        pub fn file(&self) -> PathBuf {
            self.0.join(".connections")
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn item(server: &str, user: &str, workspace: &str) -> Connection {
        Connection {
            server: server.into(),
            user: user.into(),
            workspace: workspace.into(),
        }
    }

    #[test]
    fn remembers_and_forgets_names_only() {
        let dir = Dir::new("round-trip");
        let path = dir.file();
        let mut cfg = test_config(1);
        cfg.password = Some("hunter2".into());
        assert_eq!(sync(&path, &cfg, None), Ok(vec![]));
        assert!(!path.exists());

        let ann = item("ssl:[2001:db8::1]:1666", "ann@example.org", "ann-dev");
        // Another start's plaintext server is kept; using it is refused later.
        let bob = item("plain.example:1666", "bob", "bob-dev");
        fs::write(path.with_extension("tmp"), "left by a crash").unwrap();
        for one in [&ann, &bob, &ann] {
            sync(&path, &cfg, Some((one.clone(), true))).unwrap();
        }
        assert_eq!(sync(&path, &cfg, None), Ok(vec![bob.clone(), ann.clone()]));
        assert!(bob.config(&cfg).is_err());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            r#"[["plain.example:1666","bob","bob-dev"],["ssl:[2001:db8::1]:1666","ann@example.org","ann-dev"]]"#
        );
        assert_eq!(
            fs::read_to_string(path.with_extension("tmp")).unwrap(),
            "left by a crash"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        assert_eq!(sync(&path, &cfg, Some((bob, false))), Ok(vec![ann]));
        assert!(!fs::read_to_string(&path).unwrap().contains("bob"));
    }

    #[test]
    fn refuses_logins_and_too_many_entries() {
        let dir = Dir::new("refuse");
        let path = dir.file();
        let cfg = test_config(1);
        let keep = |item| sync(&path, &cfg, Some((item, true)));
        for server in [
            "ssl:ann@host:1",
            "ssl:[ann:pw@host]:1",
            "ssl:[ann:pw]:1",
            "ssl:host/pw:1",
            "ssl:host?pw:1",
            &format!("ssl:{}:1", "h".repeat(MAX_HOST + 1)),
        ] {
            assert!(keep(item(server, "ann", "ws")).is_err(), "{server}");
        }
        assert!(keep(item("ssl:host:1", "ann:pw", "ws")).is_err());
        assert!(keep(item("ssl:host:1", "ann", "a b")).is_err());
        assert!(!path.exists());

        // The longest names the window accepts still fit in the file.
        let host = "h".repeat(MAX_HOST);
        let long = |ix| {
            item(
                &format!("ssl:{host}:{ix}"),
                &"\"".repeat(256),
                &"w".repeat(256),
            )
        };
        for ix in 1..=MAX_ENTRIES {
            keep(long(ix)).unwrap();
        }
        assert!(keep(long(99)).unwrap_err().contains("Forget one"));
        assert_eq!(keep(long(1)).unwrap().len(), MAX_ENTRIES);

        let relative = Path::new(".connections");
        assert!(sync(relative, &cfg, Some((long(1), true))).is_err());
    }

    #[test]
    fn keeps_a_file_it_does_not_understand() {
        let dir = Dir::new("foreign");
        let path = dir.file();
        let cfg = test_config(1);
        let add = || sync(&path, &cfg, Some((item("ssl:h:1", "ann", "ws"), true)));
        let large = format!("[]{}", " ".repeat(MAX_FILE as usize));
        for text in [
            "",
            "{}",
            r#"[["ssl:h:1","ann"]]"#,
            r#"[["ssl:h:1","ann","ws","secret"]]"#,
            r#"[["ssl:pw@h:1","ann","ws"]]"#,
            r#"[["ssl:h:1"," ann","ws"]]"#,
            &large,
        ] {
            fs::write(&path, text).unwrap();
            let error = add().unwrap_err();
            assert!(!error.contains("secret"), "{error}");
            assert!(sync(&path, &cfg, None).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
        fs::remove_file(&path).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.0.join("elsewhere"), &path).unwrap();
            assert!(add().is_err());
            fs::remove_file(&path).unwrap();
        }

        let lock = File::open(path.with_extension("lock")).unwrap();
        lock.lock().unwrap();
        assert!(add().unwrap_err().contains("try again"));
        assert!(!path.exists());
        drop(lock);
        add().unwrap();
    }
}

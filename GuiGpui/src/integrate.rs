//! Bounded integration requests for the native window: files with a chosen
//! revision or change, branch specifications, and copies or merges between
//! streams. Every request keeps the selection the user saw and asks the
//! server for a plan first.

use forcecraft_client::net::{CancelToken, ProxyConfig};
use forcecraft_client::session::{Config, RunFailure, Session};
use forcecraft_client::workspace::Integrated;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Copy,
    Merge,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A file or folder, optionally with a revision or change selector.
    Files { from: String, to: String },
    /// A branch specification, optionally reversed.
    Branch { name: String, reverse: bool },
    /// A copy or merge between a stream and its parent or a chosen parent.
    Stream {
        verb: Verb,
        stream: String,
        parent: Option<String>,
        reverse: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub source: Source,
    pub func: &'static str,
    pub args: Vec<String>,
}

/// Splits `path#2`, `path@7`, `path@7,9` or `path#2,4` into its path and
/// selector. Anything that is not a plain numeric selector stays in the path
/// so the server can refuse it.
pub(crate) fn split_selector(from: &str) -> (&str, &str) {
    let Some(at) = from.find(['#', '@']) else {
        return (from, "");
    };
    let (path, tail) = from.split_at(at);
    let mut chars = tail.chars();
    let mark = chars.next();
    let rest = chars.as_str();
    let ok = matches!(mark, Some('#' | '@'))
        && !rest.is_empty()
        && rest
            .chars()
            .all(|c| c.is_ascii_digit() || c == ',' || c == '@')
        && !rest.starts_with(',')
        && !rest.ends_with(',');
    match ok {
        true => (path, tail),
        false => (from, ""),
    }
}

fn safe_part(path: &str) -> bool {
    let plain = path.strip_suffix("/...").unwrap_or(path);
    plain.starts_with("//")
        && plain.len() > 2
        && !plain.contains("...")
        && !plain.contains(|c: char| {
            matches!(c, '#' | '@' | '*' | char::REPLACEMENT_CHARACTER) || c.is_control()
        })
        && !plain.starts_with("-")
}

fn safe_stream(name: &str) -> bool {
    name.starts_with("//")
        && name.len() > 2
        && !name.trim().is_empty()
        && name.trim() == name
        && !name.contains(char::is_whitespace)
        && !name.contains(char::is_control)
}

impl Request {
    pub fn files(from: String, to: String) -> Result<Self, String> {
        let (path, _) = split_selector(&from);
        if !safe_part(path) || !safe_part(&to) {
            return Err("This name cannot be requested safely; use fcc".into());
        }
        let folder = path.ends_with("/...");
        if folder != to.ends_with("/...") {
            return Err("A folder goes into a folder and a file into a file".into());
        }
        Ok(Self {
            args: vec![from.clone(), to.clone()],
            source: Source::Files { from, to },
            func: "user-integrate",
        })
    }

    pub fn branch(name: String, reverse: bool) -> Result<Self, String> {
        let name = name.trim().to_string();
        if name.is_empty()
            || name.len() > 256
            || name.starts_with('-')
            || name.contains(char::is_whitespace)
            || name.contains(char::is_control)
        {
            return Err("Branch spec: enter a name without spaces or control characters".into());
        }
        let mut args = vec!["-b".to_string(), name.clone()];
        if reverse {
            args.push("-r".into());
        }
        Ok(Self {
            source: Source::Branch { name, reverse },
            func: "user-integrate",
            args,
        })
    }

    pub fn stream(
        verb: Verb,
        stream: String,
        parent: Option<String>,
        reverse: bool,
    ) -> Result<Self, String> {
        if !safe_stream(&stream) {
            return Err("Stream: this path cannot be requested safely; use fcc".into());
        }
        let parent = parent
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty());
        if let Some(parent) = &parent {
            if !safe_stream(parent) {
                return Err("Parent stream: enter a depot stream path".into());
            }
        }
        let mut args = vec!["-S".to_string(), stream.clone()];
        if let Some(parent) = &parent {
            args.extend(["-P".to_string(), parent.clone()]);
        }
        if reverse {
            args.push("-r".into());
        }
        Ok(Self {
            source: Source::Stream {
                verb,
                stream,
                parent,
                reverse,
            },
            func: match verb {
                Verb::Copy => "user-copy",
                Verb::Merge => "user-merge",
            },
            args,
        })
    }

    pub fn args(&self, trial: bool) -> Vec<String> {
        let mut args = Vec::new();
        if trial {
            args.push("-n".into());
        }
        args.extend(self.args.iter().cloned());
        args
    }

    pub fn is_branch(&self) -> bool {
        matches!(self.source, Source::Branch { .. })
    }

    pub fn is_stream(&self) -> bool {
        matches!(self.source, Source::Stream { .. })
    }

    fn direction(parent: &Option<String>, reverse: bool) -> String {
        match (reverse, parent) {
            (false, Some(parent)) => format!("to {parent}"),
            (false, None) => "to its parent".into(),
            (true, Some(parent)) => format!("from {parent}"),
            (true, None) => "from its parent".into(),
        }
    }

    pub fn title(&self) -> String {
        match &self.source {
            Source::Files { from, to } => format!("From {from} into {to}"),
            Source::Branch { name, reverse } => match reverse {
                true => format!("Integrate branch {name} backwards"),
                false => format!("Integrate branch {name}"),
            },
            Source::Stream {
                verb,
                stream,
                parent,
                reverse,
            } => {
                let word = match verb {
                    Verb::Copy => "Copy",
                    Verb::Merge => "Merge",
                };
                format!(
                    "{word} stream {stream} {}",
                    Self::direction(parent, *reverse)
                )
            }
        }
    }

    #[allow(clippy::wrong_self_convention)]
    pub fn ask_tail(&self) -> String {
        match &self.source {
            Source::Files { to, .. } => format!("Integrate into {to}?"),
            Source::Branch { name, reverse } => match reverse {
                true => format!("Integrate branch {name} backwards?"),
                false => format!("Integrate branch {name}?"),
            },
            Source::Stream {
                verb,
                stream,
                parent,
                reverse,
            } => {
                let word = match verb {
                    Verb::Copy => "Copy",
                    Verb::Merge => "Merge",
                };
                format!(
                    "{word} stream {stream} {}?",
                    Self::direction(parent, *reverse)
                )
            }
        }
    }

    pub fn confirm_label(&self) -> &'static str {
        match self.source {
            Source::Stream {
                verb: Verb::Copy, ..
            } => "Confirm copy",
            Source::Stream {
                verb: Verb::Merge, ..
            } => "Confirm merge",
            _ => "Confirm integrate",
        }
    }

    pub fn stop_message(&self) -> &'static str {
        match self.source {
            Source::Stream {
                verb: Verb::Copy, ..
            } => "Not copied",
            Source::Stream {
                verb: Verb::Merge, ..
            } => "Not merged",
            _ => "Not integrated",
        }
    }

    pub fn stop_label(&self) -> &'static str {
        match self.source {
            Source::Stream {
                verb: Verb::Copy, ..
            } => "Do not copy",
            Source::Stream {
                verb: Verb::Merge, ..
            } => "Do not merge",
            _ => "Do not integrate",
        }
    }
}

/// Runs one integration or its plan over an explicit proxy. Blocks on the
/// network. The same rules as the workspace helpers apply: a trial never
/// writes, and a failure after the command started keeps what may have been
/// done visible.
pub fn run(
    cfg: &Config,
    root: &str,
    req: &Request,
    trial: bool,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Integrated, String> {
    let mut cfg = cfg.clone();
    cfg.cwd = root.to_string();
    let mut ui = Integrated::default();
    let args = req.args(trial);
    let session =
        Session::open_with_proxy_and_cancel_report(&cfg, &mut ui, Some(cancel.clone()), proxy)
            .map_err(RunFailure::message)?;
    let outcome = session
        .run_cancellable(req.func, &args)
        .map_err(|failure| match trial {
            true => failure.message(),
            false => format!(
                "{}. Some files may be open now; look at the open files",
                failure.message()
            ),
        })?;
    let opened = ui.new + ui.changed + ui.deleted + ui.resolve;
    if opened == 0 || outcome.error || ui.failed > 0 {
        let done = ui.count();
        let note = ui
            .note
            .take()
            .unwrap_or_else(|| "the server gave no answer".into());
        if !trial || opened == 0 {
            return Err(match done.is_empty() {
                true => note,
                false => format!("{note} · {done}"),
            });
        }
        ui.note = Some(note);
    }
    Ok(ui)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors_stay_attached_to_their_source() {
        assert_eq!(split_selector("//depot/a#2"), ("//depot/a", "#2"));
        assert_eq!(split_selector("//depot/a@7,7"), ("//depot/a", "@7,7"));
        assert_eq!(split_selector("//depot/a@7,@7"), ("//depot/a", "@7,@7"));
        assert_eq!(split_selector("//depot/...@7,9"), ("//depot/...", "@7,9"));
        assert_eq!(split_selector("//depot/a b"), ("//depot/a b", ""));
        assert_eq!(split_selector("//depot/a@bad"), ("//depot/a@bad", ""));
        assert_eq!(split_selector("//depot/a#"), ("//depot/a#", ""));
    }

    #[test]
    fn requests_hold_exactly_the_chosen_selection() {
        let file = Request::files("//depot/a#2".into(), "//new/a".into()).unwrap();
        assert_eq!(file.func, "user-integrate");
        assert_eq!(file.args(true), ["-n", "//depot/a#2", "//new/a"]);
        assert!(Request::files("//depot/a#2".into(), "//new/...".into()).is_err());
        assert!(Request::files("//depot/...@7,7".into(), "//new/...".into()).is_ok());
        assert!(Request::files("//depot/a@=7".into(), "//new/a".into()).is_err());

        let branch = Request::branch("br".into(), true).unwrap();
        assert_eq!(branch.args(false), ["-b", "br", "-r"]);
        assert_eq!(branch.ask_tail(), "Integrate branch br backwards?");
        assert!(Request::branch(" ".into(), false).is_err());
        assert!(Request::branch("a b".into(), false).is_err());

        let copy = Request::stream(
            Verb::Copy,
            "//streams/dev".into(),
            Some("//streams/main".into()),
            true,
        )
        .unwrap();
        assert_eq!(
            copy.args(true),
            ["-n", "-S", "//streams/dev", "-P", "//streams/main", "-r"]
        );
        assert_eq!(copy.confirm_label(), "Confirm copy");
        assert_eq!(copy.stop_message(), "Not copied");
        assert_eq!(
            copy.ask_tail(),
            "Copy stream //streams/dev from //streams/main?"
        );
        let merge = Request::stream(Verb::Merge, "//streams/dev".into(), None, false).unwrap();
        assert_eq!(merge.func, "user-merge");
        assert_eq!(
            merge.ask_tail(),
            "Merge stream //streams/dev to its parent?"
        );
        assert!(Request::stream(Verb::Copy, "//streams/a b".into(), None, false).is_err());
    }
}

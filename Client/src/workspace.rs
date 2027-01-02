//! Read, save and delete one workspace specification.
//!
//! `cfg.client` names the workspace, and [`Spec::parse`] refuses a form of
//! another one. The server does not notice that the workspace changed meanwhile,
//! so that is checked here.
//!
//! Also gets files of that workspace, checks them out, adds,
//! deletes, renames, reverts, shelves and submits them, and edits changelists.

use crate::net::{self, CancelToken, ProxyConfig};
use crate::session::{Config, Outcome, RunFailure, Session};
use crate::ui::Ui;
use crate::utils::IgnoreRules;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The editable fields. Everything else keeps its bytes from `source`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub root: String,
    pub host: String,
    pub stream: String,
    pub description: Vec<String>,
    pub view: Vec<String>,
    /// False for the template of a workspace that is not stored yet.
    pub exists: bool,
    source: String,
}

/// The key of a line that starts a field.
fn key(line: &str) -> Option<&str> {
    let (key, _) = line.split_once(':')?;
    (!key.is_empty() && !key.starts_with('#') && !key.contains(char::is_whitespace)).then_some(key)
}

/// The line range of one field, up to the next field or top-level comment.
fn block(lines: &[&str], name: &str) -> Option<std::ops::Range<usize>> {
    let start = lines.iter().position(|line| key(line) == Some(name))?;
    let more = lines[start + 1..]
        .iter()
        .take_while(|line| line.trim().is_empty() || line.starts_with([' ', '\t']))
        .count();
    Some(start..start + 1 + more)
}

fn values(text: &str, name: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let Some(range) = block(&lines, name) else {
        return Vec::new();
    };
    let first = lines[range.start][name.len() + 1..].trim();
    let mut all: Vec<String> = Some(first)
        .filter(|first| !first.is_empty())
        .into_iter()
        .chain(lines[range.start + 1..range.end].iter().map(|l| l.trim()))
        .map(|line| line.replace('\t', " "))
        .collect();
    while all.last().is_some_and(String::is_empty) {
        all.pop();
    }
    all
}

/// The description in a form, with its indentation and blank lines.
fn description(form: &str) -> Vec<String> {
    const NAME: &str = "Description";
    let lines: Vec<&str> = form.lines().collect();
    let Some(range) = block(&lines, NAME) else {
        return Vec::new();
    };
    let first = lines[range.start][NAME.len() + 1..].trim();
    let rest = lines[range.start + 1..range.end]
        .iter()
        .map(|line| line.strip_prefix('\t').unwrap_or(line.trim_start()));
    let mut all: Vec<String> = Some(first)
        .filter(|first| !first.is_empty())
        .into_iter()
        .chain(rest)
        .map(|line| line.trim_end().to_string())
        .collect();
    while all.last().is_some_and(String::is_empty) {
        all.pop();
    }
    all
}

/// Puts `new` into the field, or removes the field when `new` is empty.
fn replace(text: &str, name: &str, new: &[String], list: bool) -> String {
    let mut lines: Vec<&str> = text.lines().collect();
    let body = match new {
        [] => String::new(),
        [one] if !list => format!("{name}:\t{one}\n"),
        many => format!("{name}:\n\t{}\n", many.join("\n\t")),
    };
    let range = block(&lines, name).unwrap_or(lines.len()..lines.len());
    lines.splice(range, (!body.is_empty()).then_some(body.as_str()));
    lines.join("\n").trim_end().to_string() + "\n"
}

/// Drops the help the server puts before every form; saving it would store it.
fn without_help(text: &str) -> String {
    let start = text
        .lines()
        .take_while(|line| line.trim().is_empty() || line.starts_with('#'))
        .count();
    text.lines()
        .skip(start)
        .flat_map(|line| [line, "\n"])
        .collect()
}

/// Splits a view line at blanks outside quotes. `None` for an open quote.
fn view_paths(line: &str) -> Option<Vec<String>> {
    let (mut paths, mut path, mut quoted) = (Vec::new(), String::new(), false);
    for ch in line.chars().chain([' ']) {
        match ch {
            '"' => quoted = !quoted,
            ' ' | '\t' if !quoted => {
                if !path.is_empty() {
                    paths.push(std::mem::take(&mut path));
                }
            }
            _ => path.push(ch),
        }
    }
    (!quoted).then_some(paths)
}

impl Spec {
    fn parse(text: &str, name: &str) -> Result<Self, String> {
        let source = without_help(text);
        let one = |field: &str| values(&source, field).join(" ");
        let stored = one("Client");
        if stored != name {
            return Err(format!(
                "Workspace: the server calls it '{stored}', not '{name}'"
            ));
        }
        // The server stamps this on every stored workspace.
        let exists = !one("Update").is_empty();
        Ok(Self {
            // The template suggests a directory of the server's choosing.
            root: if exists { one("Root") } else { String::new() },
            host: one("Host"),
            stream: one("Stream"),
            description: values(&source, "Description"),
            view: values(&source, "View"),
            exists,
            source,
        })
    }

    /// Says what the server would store without complaint but could not use.
    fn check(&self, name: &str) -> Result<(), String> {
        let texts = [&self.root, &self.host, &self.stream];
        let mut all = texts.into_iter().chain(&self.description).chain(&self.view);
        if all.any(|text| text.contains(char::is_control)) {
            return Err("A field contains a control character".into());
        }
        if self.root.trim().is_empty() {
            return Err("Root: enter the directory that holds the files".into());
        }
        if !self.stream.trim().is_empty() {
            // The view is generated from the stream while saving.
            return Ok(());
        }
        let mut mapped = false;
        for line in self.view.iter().map(|line| line.trim()) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let paths = view_paths(line).unwrap_or_default();
            let valid = match &paths[..] {
                [depot, local] => {
                    let depot = depot.strip_prefix(['-', '+', '&']).unwrap_or(depot);
                    let local = local.strip_prefix(&format!("//{name}/"));
                    depot.len() > 2
                        && depot.starts_with("//")
                        && local.is_some_and(|rest| !rest.is_empty())
                }
                _ => false,
            };
            if !valid {
                return Err(format!(
                    "View: '{line}' is not like //depot/... //{name}/... \
                     (quote paths with spaces)"
                ));
            }
            mapped = true;
        }
        if mapped {
            Ok(())
        } else {
            Err("View: enter at least one mapping".into())
        }
    }

    fn render(&self) -> String {
        let one = |text: &str| -> Vec<String> {
            Some(text.trim().to_string())
                .filter(|text| !text.is_empty())
                .into_iter()
                .collect()
        };
        let mut description = self.description.clone();
        while description.last().is_some_and(|l| l.trim().is_empty()) {
            description.pop();
        }
        let view: Vec<String> = self
            .view
            .iter()
            .map(|line| line.trim().to_string())
            .filter(|line| !line.is_empty())
            .collect();
        let mut text = self.source.clone();
        for (name, new, list) in [
            ("Host", one(&self.host), false),
            ("Description", description, true),
            ("Root", one(&self.root), false),
            ("Stream", one(&self.stream), false),
            ("View", view, true),
        ] {
            if values(&text, name) != new {
                text = replace(&text, name, &new, list);
            }
        }
        text
    }

    /// What identifies a version. Reading or using a workspace may move
    /// `Access` without changing it.
    fn version(&self) -> String {
        replace(&self.source, "Access", &[], false)
    }
}

#[derive(Default)]
struct Reply {
    said: Option<String>,
    refused: Option<String>,
}

impl Ui for Reply {
    fn line(&mut self, text: &str, error: bool) {
        let slot = if error {
            &mut self.refused
        } else {
            &mut self.said
        };
        slot.get_or_insert_with(|| crate::query::display(text));
    }

    fn text(&mut self, _data: &[u8]) {}

    fn debug(&mut self, _text: &str) {}

    fn password(&mut self, _prompt: &str) -> Result<String, String> {
        Err("the server asked for a password; run `fcc login`, then try again".into())
    }
}

/// Runs one command. A write that breaks off after the connection stood may
/// have been carried out, and the error says so.
fn run(
    cfg: &Config,
    func: &str,
    args: &[&str],
    write: bool,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<(Outcome, Option<String>), String> {
    let mut reply = Reply::default();
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let session =
        Session::open_with_proxy_and_cancel_report(cfg, &mut reply, Some(cancel.clone()), proxy)
            .map_err(RunFailure::message)?;
    let result = session.run_cancellable(func, &args);
    let unknown = |error: String| match write {
        true => format!("{error}. The server may already have done it; look before trying again"),
        false => error,
    };
    match result {
        Ok(outcome) if outcome.error => {
            let refused = reply
                .refused
                .unwrap_or_else(|| "the server refused the request".into());
            // Part of it may have been done before something failed.
            Err(match reply.said.filter(|_| write) {
                Some(said) => format!("{refused} · {said}"),
                None => refused,
            })
        }
        // An answered write is done, even if a cancel came in late.
        Ok(_) if !write && cancel.is_cancelled() => Err(net::cancelled_message()),
        Ok(outcome) => Ok((outcome, reply.said)),
        Err(failure) => Err(unknown(failure.message())),
    }
}

/// The workspace `cfg.client`, or the server's template if it is not stored.
/// Blocks on the network, like everything here.
pub fn read(
    cfg: &Config,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Spec, String> {
    let (outcome, _) = run(
        cfg,
        "user-client",
        &["-o", &cfg.client],
        false,
        cancel,
        proxy,
    )?;
    let text = outcome.spec.ok_or("the server sent no workspace form")?;
    Spec::parse(&text, &cfg.client)
}

/// Saves `spec`, which came from [`read`] with the same `cfg`. Refuses when the
/// stored workspace has changed since. Returns the server's answer.
///
/// ponytail: another writer can still slip in between the check and the save.
/// Closing that gap needs a conditional save in the server.
pub fn save(
    cfg: &Config,
    spec: &Spec,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    spec.check(&cfg.client)?;
    if read(cfg, cancel, proxy)?.version() != spec.version() {
        return Err(
            "Someone changed this workspace meanwhile. Nothing saved; close it and open it again"
                .into(),
        );
    }
    let mut cfg = cfg.clone();
    cfg.input_spec = Some(spec.render());
    let (_, said) = run(&cfg, "user-client", &["-i"], true, cancel, proxy)?;
    Ok(said.unwrap_or_else(|| format!("Client {} saved.", cfg.client)))
}

/// Deletes the workspace `cfg.client`. Never forces: the server refuses while
/// files are open in it. Files on disk stay.
pub fn delete(
    cfg: &Config,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let (_, said) = run(
        cfg,
        "user-client",
        &["-d", &cfg.client],
        true,
        cancel,
        proxy,
    )?;
    Ok(said.unwrap_or_else(|| format!("Client {} deleted.", cfg.client)))
}

/// `@name`, if it can only mean this label.
fn label_mark(name: &str) -> Result<String, String> {
    let number = name.bytes().all(|byte| byte.is_ascii_digit());
    if number || !plain(name) || name.contains([',', '%']) || name.starts_with(['=', '-']) {
        return Err("This label name cannot be requested safely; use fcc".into());
    }
    Ok(format!("@{name}"))
}

/// Makes the whole workspace what the label holds: other files leave it. Never
/// replaces local work. `root` and `seen` are as for [`act`].
pub fn get_label(
    cfg: &Config,
    root: &str,
    label: &str,
    seen: &AtomicUsize,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let files = format!("//...{}", label_mark(label)?);
    // Without this an empty label would empty the workspace.
    let mut holds = false;
    crate::query::records(
        cfg,
        "user-files",
        &["-m", "1", &files],
        "depotFile",
        1,
        cancel,
        proxy,
        &mut |_| holds = true,
    )?;
    if !holds {
        return Err(format!("Label {label} holds no files"));
    }
    let mut cfg = cfg.clone();
    cfg.cwd = root.to_string();
    sync(&cfg, &files, seen, cancel, proxy)
}

#[derive(Default)]
struct Tagged {
    files: usize,
    said: Option<String>,
    refused: Option<String>,
}

impl Ui for Tagged {
    fn line(&mut self, text: &str, error: bool) {
        let done = [" - added", " - updated", " - deleted"];
        if !error && text.starts_with("//") && done.iter().any(|end| text.ends_with(end)) {
            self.files += 1;
            return;
        }
        let slot = if error {
            &mut self.refused
        } else {
            &mut self.said
        };
        slot.get_or_insert_with(|| {
            crate::query::display(text.strip_prefix("fcc: ").unwrap_or(text))
        });
    }

    fn text(&mut self, _data: &[u8]) {}

    fn debug(&mut self, _text: &str) {}

    fn password(&mut self, prompt: &str) -> Result<String, String> {
        Reply::default().password(prompt)
    }
}

/// Puts `files` into a label, or takes them out of it. Going in, the label is made if there is none: one file with its
/// revision, such as `//depot/a#3`, or the newest of a folder that ends in `/...`.
pub fn tag(
    cfg: &Config,
    label: &str,
    files: &str,
    out: bool,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    label_mark(label)?;
    let name = match files.strip_suffix("/...") {
        Some(folder) => folder,
        None => files.rsplit_once('#').map_or(files, |(name, _)| name),
    };
    if name.is_empty() || label.is_empty() || !files.starts_with("//") || !plain(name) {
        return Err("This name cannot be requested safely; use fcc".into());
    }
    let mut ui = Tagged::default();
    let args: &[&str] = match out {
        true => &["-d", "-l", label, files],
        false => &["-l", label, files],
    };
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let outcome =
        Session::open_with_proxy_and_cancel_report(cfg, &mut ui, Some(cancel.clone()), proxy)
            .map_err(RunFailure::message)?
            .run_cancellable("user-tag", &args)
            .map_err(|error| {
                format!(
                    "{}. The label may have changed already; look at it",
                    error.message()
                )
            })?;
    if outcome.error || ui.refused.is_some() {
        return Err(ui
            .refused
            .unwrap_or_else(|| "the server refused the request".into()));
    }
    match ui.files {
        0 => Err(ui
            .said
            .unwrap_or_else(|| "the server gave no answer".into())),
        n => {
            let count = if n == 1 { "1 file".into() } else { format!("{n} files") };
            let done = if out { "taken out of" } else { "put into" };
            Ok(format!("{count} {done} label {label}"))
        }
    }
}

/// What is edited as the text of its form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Label,
    Job,
}

/// The form of one label or job, as it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sheet {
    pub form: Form,
    pub name: String,
    pub text: String,
    /// False for the template of a label that is not stored yet.
    pub exists: bool,
}

impl Form {
    pub fn word(self) -> &'static str {
        match self {
            Self::Label => "label",
            Self::Job => "job",
        }
    }

    /// The command, if it can only mean this one.
    fn func(self, name: &str) -> Result<&'static str, String> {
        match self {
            Self::Label if name.is_empty() => Err("Enter a name first".into()),
            Self::Label => label_mark(name).map(|_| "user-label"),
            Self::Job => job_name(name).map(|_| "user-job"),
        }
    }
}

impl Sheet {
    /// What the server stamps by itself is no change.
    fn version(&self) -> (bool, String) {
        let text = replace(&self.text, "Access", &[], false);
        (self.exists, replace(&text, "Update", &[], false))
    }
}

/// Reads the form of a label or a stored job.
pub fn read_form(
    cfg: &Config,
    form: Form,
    name: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Sheet, String> {
    let func = form.func(name)?;
    let (text, exists) = match form {
        Form::Job => (job_form(cfg, name, cancel, proxy)?, true),
        Form::Label => {
            let (outcome, _) = run(cfg, func, &["-o", name], false, cancel, proxy)?;
            let text = without_help(&outcome.spec.ok_or("the server sent no label form")?);
            if values(&text, "Label") != [name] {
                return Err(format!("The server sent the form of another label, not {name}"));
            }
            let exists = !values(&text, "Update").is_empty();
            (text, exists)
        }
    };
    let name = name.to_string();
    Ok(Sheet { form, name, text, exists })
}

/// Saves `text` in place of a form that came from [`read_form`]. Refuses another
/// name, and when the stored form has changed since.
///
/// ponytail: another writer can still slip in between, as in [`save`].
pub fn save_form(
    cfg: &Config,
    read: &Sheet,
    text: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let (word, name) = (read.form.word(), &read.name);
    let func = read.form.func(name)?;
    // A field of the window takes no tab, and not every server takes spaces.
    let text: String = text
        .lines()
        .map(|line| match line.strip_prefix(' ') {
            Some(rest) => format!("\t{}\n", rest.trim_start_matches(' ')),
            None => format!("{line}\n"),
        })
        .collect();
    let field = match read.form {
        Form::Label => "Label",
        Form::Job => "Job",
    };
    let named = text.lines().filter(|line| key(line) == Some(field)).count();
    if named != 1 || values(&text, field) != [name.as_str()] {
        return Err(format!("The form must keep its line {field}: {name}. Nothing saved"));
    }
    if read_form(cfg, read.form, name, cancel, proxy)?.version() != read.version() {
        return Err(format!(
            "Someone changed {word} {name} meanwhile. Nothing saved; close it and open it again"
        ));
    }
    let mut cfg = cfg.clone();
    cfg.input_spec = Some(text);
    let (_, said) = run(&cfg, func, &["-i"], true, cancel, proxy)?;
    said.ok_or_else(|| "the server gave no answer".into())
}

/// Deletes a label or a job. Never forces: the server refuses for a locked label
/// and for a job that a changelist fixes.
pub fn delete_form(
    cfg: &Config,
    form: Form,
    name: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let (_, said) = run(cfg, form.func(name)?, &["-d", name], true, cancel, proxy)?;
    said.ok_or_else(|| "the server gave no answer".into())
}

/// A change to a job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobEdit {
    New(String),
    /// The job, its new description, and the one that was read.
    Describe(String, String, String),
    /// The job and its new status.
    Status(String, &'static str),
    /// The job and the changelist that fixes it, or does not any more.
    Fix(String, u32, bool),
}

fn job_name(name: &str) -> Result<&str, String> {
    match plain(name) && !name.is_empty() && !name.starts_with('-') {
        true => Ok(name),
        false => Err("This job name cannot be requested safely; use fcc".into()),
    }
}

/// The form of a stored job without the help.
fn job_form(
    cfg: &Config,
    name: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let args = ["-o", job_name(name)?];
    let (outcome, _) = run(cfg, "user-job", &args, false, cancel, proxy)?;
    let form = without_help(&outcome.spec.ok_or("the server sent no job form")?);
    // The server offers an empty form for a job it does not have.
    if values(&form, "Job") != [name] || values(&form, "Date").is_empty() {
        return Err(format!("Job {name} is gone, or has no date; use fcc job"));
    }
    Ok(form)
}

/// The description of a job, to be edited.
pub fn read_job(
    cfg: &Config,
    name: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    Ok(description(&job_form(cfg, name, cancel, proxy)?).join("\n"))
}

/// All of a job, and the changelists that fix it, to be read.
pub fn show_job(
    cfg: &Config,
    name: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let mut text = job_form(cfg, name, cancel, proxy)?.trim_end().to_string() + "\n\n";
    let mut fixes = 0;
    let args = ["-j", name];
    crate::query::records(
        cfg,
        "user-fixes",
        &args,
        "job",
        1_000,
        cancel,
        proxy,
        &mut |fix| {
            let field = |name: &str| fix[name].as_str().unwrap_or_default().to_string();
            let (change, date) = (field("change"), field("date"));
            let (user, status) = (field("user"), field("status"));
            text += &format!("Fixed by {change} on {date} by {user} ({status})\n");
            fixes += 1;
        },
    )?;
    if fixes == 0 {
        text += "No changelist fixes it\n";
    }
    Ok(text)
}

/// Never tries twice. Returns what happened.
pub fn edit_job(
    cfg: &Config,
    what: &JobEdit,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let done = |said: Option<String>, word: &str| match said {
        Some(said) if said.contains(word) => Ok(said),
        said => Err(said.unwrap_or_else(|| "the server gave no answer".into())),
    };
    let lines = |text: &str| text.lines().map(str::to_string).collect::<Vec<_>>();
    let form = match what {
        JobEdit::New(text) => {
            let (outcome, _) = run(cfg, "user-job", &["-o"], false, cancel, proxy)?;
            let form = without_help(&outcome.spec.ok_or("the server sent no job form")?);
            replace(&form, "Description", &lines(text), true)
        }
        JobEdit::Describe(name, text, read) => {
            let form = job_form(cfg, name, cancel, proxy)?;
            if description(&form).join("\n") != *read {
                let text = format!("Job {name} has another description by now; read it again");
                return Err(text);
            }
            replace(&form, "Description", &lines(text), true)
        }
        JobEdit::Status(name, status) => {
            let form = job_form(cfg, name, cancel, proxy)?;
            replace(&form, "Status", &[status.to_string()], false)
        }
        JobEdit::Fix(name, change, fixes) => {
            let (change, name) = (change.to_string(), job_name(name)?);
            let (args, word): (&[&str], _) = match fixes {
                true => (&["-c", &change, name], " fixed by "),
                false => (&["-d", "-c", &change, name], "Deleted fix "),
            };
            return done(run(cfg, "user-fix", args, true, cancel, proxy)?.1, word);
        }
    };
    let mut cfg = cfg.clone();
    cfg.input_spec = Some(form);
    done(
        run(&cfg, "user-job", &["-i"], true, cancel, proxy)?.1,
        "Job ",
    )
}

/// Moves the workspace `cfg.client` to another stream. Files on disk change with
/// the next sync. Never forces: the server refuses while files are open.
pub fn switch(
    cfg: &Config,
    stream: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    if !stream.starts_with("//") || !plain(stream) {
        return Err("This name cannot be requested safely; use fcc".into());
    }
    let args = ["-s", "-S", stream];
    let (_, said) = run(cfg, "user-client", &args, true, cancel, proxy).map_err(|error| {
        // Both servers advise a flag that would lose something here.
        if error.contains("static view") {
            "This workspace has a view of its own. To replace it, choose Edit and put the stream \
             into its Stream field"
                .into()
        } else if error.contains("files opened") {
            "Files are open in this workspace; submit or revert them first".into()
        } else {
            error
        }
    })?;
    said.ok_or_else(|| "The server did not switch the workspace; it may be too old".into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Opens a file for edit and makes the local copy writable.
    Edit,
    /// Opens a file for delete. The submit deletes it, here too.
    Delete,
    /// Gives up the open file and puts the submitted text back.
    Revert,
    /// Gets the newest revision of a file, or of all below a folder. Never
    /// replaces local work.
    Sync,
}

/// The workspace folder, if a program on this computer may change files in it.
///
/// The server names the folder. Ask the user before trusting it: a hostile
/// server could otherwise point at any folder that passes these checks.
pub fn local_root(spec: &Spec, host: &str) -> Result<String, String> {
    if !spec.exists {
        return Err("This workspace is not saved yet; create it first".into());
    }
    if !spec.host.is_empty() && !spec.host.eq_ignore_ascii_case(host) {
        return Err(format!("This workspace belongs to computer {}", spec.host));
    }
    let root = spec.root.trim();
    let folder = Path::new(root);
    let real = match folder.canonicalize() {
        Ok(real) if folder.is_absolute() && real.is_dir() => real,
        _ => {
            let root = crate::query::display(root);
            return Err(format!(
                "The workspace folder {root} is not on this computer"
            ));
        }
    };
    let home = net::home_file("").canonicalize();
    if real.parent().is_none() || home.is_ok_and(|home| home.starts_with(&real)) {
        return Err(format!(
            "The workspace folder {root} holds more than a workspace; use fcc for its files"
        ));
    }
    Ok(root.to_string())
}

/// What a sync, an add or a shelf command did. The server announces a file
/// before it is written, so `seen` only tells how far a sync is.
struct Synced<'a> {
    seen: &'a AtomicUsize,
    removed: usize,
    open: usize,
    resolve: usize,
    /// New files are wanted, so one the server knows is no failure.
    only_new: bool,
    known: usize,
    failed: usize,
    first: Option<String>,
    note: Option<String>,
    /// The last line about no file in particular.
    last: Option<String>,
}

impl Ui for Synced<'_> {
    fn line(&mut self, text: &str, error: bool) {
        let known = text.ends_with(" - can't add existing file")
            || text.contains(" - can't add (already opened for ")
            // Servers before fork #128.
            || text.contains(" - can't add (already open for ");
        if error && self.only_new && known {
            self.known += 1;
        } else if error {
            self.failed += 1;
            let text = text.strip_prefix("fcc: ").unwrap_or(text);
            self.first
                .get_or_insert_with(|| crate::query::display(text));
        } else if text.contains(" - refreshing ")
            || text.contains(" - updating ")
            || text.contains(" - added as ")
            || text.ends_with(" - opened for add")
            || text.contains(" - unshelved, opened for ")
            // `edit //depot/a#1`, from a shelve.
            || (!text.starts_with("//") && text.contains(" //"))
        {
            self.seen.fetch_add(1, Ordering::Relaxed);
        } else if text.contains(" - deleted as ") {
            self.removed += 1;
        } else if text.ends_with(" - is opened and not being changed") {
            self.open += 1;
        } else if text.contains(" - must resolve ") {
            self.resolve += 1;
        } else if text.contains(" - currently opened for ") {
            // Not an error everywhere; for one chosen file it is.
            match self.only_new {
                true => self.known += 1,
                false => self.failed += 1,
            }
            self.first
                .get_or_insert_with(|| crate::query::display(text));
        } else if !text.starts_with("//") {
            self.last = Some(crate::query::display(text));
        }
    }

    fn warning(&mut self, text: &str) {
        self.note.get_or_insert_with(|| crate::query::display(text));
    }

    fn text(&mut self, _data: &[u8]) {}

    fn debug(&mut self, _text: &str) {}

    fn password(&mut self, prompt: &str) -> Result<String, String> {
        Reply::default().password(prompt)
    }
}

impl<'a> Synced<'a> {
    fn new(seen: &'a AtomicUsize) -> Self {
        Synced {
            seen,
            removed: 0,
            open: 0,
            resolve: 0,
            only_new: false,
            known: 0,
            failed: 0,
            first: None,
            note: None,
            last: None,
        }
    }

    /// The first refusal, how many more there were, and what was done.
    fn failure(self, did: &str) -> String {
        let first = self.first.or(self.note);
        let mut text = first.unwrap_or_else(|| "the server refused the request".into());
        if self.failed > 1 {
            text.push_str(&format!(" (and {} more)", self.failed - 1));
        }
        if !did.is_empty() {
            text.push_str(&format!(" · {did}"));
        }
        text
    }
}

fn files(n: usize, what: &str) -> Option<String> {
    match n {
        0 => None,
        1 => Some(format!("1 file {what}")),
        n => Some(format!("{n} files {what}")),
    }
}

fn sync(
    cfg: &Config,
    path: &str,
    seen: &AtomicUsize,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    const AGAIN: &str = "Get the newest again for the rest";
    let mut ui = Synced::new(seen);
    let result =
        Session::open_with_proxy_and_cancel_report(cfg, &mut ui, Some(cancel.clone()), proxy)
            .and_then(|session| session.run_cancellable("user-sync", &[path.to_string()]));
    let did = |updated: usize| {
        let parts = [
            files(updated, "updated"),
            files(ui.removed, "removed"),
            files(ui.open, "open, to be resolved"),
        ];
        parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
    };
    let outcome = match result {
        Ok(outcome) => outcome,
        Err(RunFailure::Cancelled(report)) => {
            let did = did(report.transferred.len());
            return Ok(match did.is_empty() {
                true => "Stopped; nothing changed".into(),
                false => format!("Stopped: {did}. {AGAIN}"),
            });
        }
        Err(RunFailure::Transport(error)) if seen.load(Ordering::Relaxed) > 0 => {
            return Err(format!("{error}. Some files are updated. {AGAIN}"));
        }
        Err(failure) => return Err(failure.message()),
    };
    let did = did(outcome.transferred);
    if outcome.error || ui.failed > 0 {
        return Err(ui.failure(&did));
    }
    Ok(match did.is_empty() {
        true => ui.note.unwrap_or_else(|| "Already up to date".into()),
        false => did,
    })
}

/// Whether the server takes `name` for this one file and no other.
fn plain(name: &str) -> bool {
    !name.contains("...")
        && !name.contains(|c: char| {
            matches!(c, '#' | '@' | '*' | char::REPLACEMENT_CHARACTER) || c.is_control()
        })
}

fn shown(path: &Path) -> String {
    crate::query::display(&path.to_string_lossy())
}

/// Where `path` lies below `root`. Resolves its folders only: a link would name
/// what it points at.
fn inside(root: &str, path: &Path) -> Result<PathBuf, String> {
    let real = Path::new(root)
        .canonicalize()
        .map_err(|e| format!("{root}: {e}"))?;
    let parent = path.parent().and_then(|parent| parent.canonicalize().ok());
    let inside = parent.as_ref().and_then(|p| p.strip_prefix(&real).ok());
    match (inside, path.file_name()) {
        (Some(inside), Some(name)) => Ok(inside.join(name)),
        _ => Err(format!(
            "{} is not in the workspace folder {root}",
            shown(path)
        )),
    }
}

/// Most files one add names.
const MAX_ADDS: usize = 20_000;

/// The plain files in and below `folder`, seen from `root`, and how many hidden
/// names and links were left out, each folder counting once. A folder that
/// cannot be read ends it: half a folder would look complete.
fn below(root: &str, folder: &Path, cancel: &CancelToken) -> Result<(Vec<PathBuf>, usize), String> {
    let fail = |path: &Path, e: std::io::Error| format!("{}: {e}. Nothing added", shown(path));
    let real = Path::new(root)
        .canonicalize()
        .map_err(|e| fail(Path::new(root), e))?;
    let start = folder.canonicalize().map_err(|e| fail(folder, e))?;
    let start = start
        .strip_prefix(&real)
        .map_err(|_| format!("{} is not in the workspace folder {root}", shown(folder)))?;
    let (mut found, mut left) = (Vec::new(), 0);
    let mut open = vec![start.to_path_buf()];
    while let Some(inside) = open.pop() {
        if cancel.is_cancelled() {
            return Err(net::cancelled_message());
        }
        let here = real.join(&inside);
        for entry in std::fs::read_dir(&here).map_err(|e| fail(&here, e))? {
            let entry = entry.map_err(|e| fail(&here, e))?;
            let kind = entry.file_type().map_err(|e| fail(&entry.path(), e))?;
            let path = inside.join(entry.file_name());
            // Hidden as for reconcile.
            if entry.file_name().as_encoded_bytes().starts_with(b".") {
                left += 1;
            } else if kind.is_dir() {
                open.push(path);
            } else if kind.is_file() {
                found.push(path);
            } else {
                left += 1;
            }
        }
    }
    found.sort();
    Ok((found, left))
}

/// How a request names a file [`inside`] the workspace folder.
fn request_name(inside: &Path) -> Result<String, String> {
    let parts: Option<Vec<&str>> = inside.iter().map(|part| part.to_str()).collect();
    // `./` keeps a leading `-` from being an option.
    parts
        .map(|parts| format!("./{}", parts.join("/")))
        .filter(|name| plain(name))
        .ok_or_else(|| {
            let shown = shown(inside);
            format!("{shown} cannot be requested safely; use fcc")
        })
}

/// Whether the file `from` can get the name `to`. Only `force` replaces a file.
pub fn check_move(from: &Path, to: &Path, force: bool) -> Result<(), String> {
    let kind = from
        .symlink_metadata()
        .map_err(|error| format!("source file not found: {} ({error})", from.display()))?
        .file_type();
    if !kind.is_file() && !kind.is_symlink() {
        return Err(format!("source is not a file: {}", from.display()));
    }
    if let Ok(there) = to.symlink_metadata() {
        // Another spelling of the same name, where the disk ignores case.
        let same = !there.is_symlink() && from.canonicalize().ok() == to.canonicalize().ok();
        if !same && (!force || there.is_dir()) {
            return Err(format!("destination already exists: {}", to.display()));
        }
    }
    let folder = to.ancestors().skip(1).find(|folder| folder.exists());
    if folder.is_some_and(|folder| !folder.is_dir()) {
        return Err(format!("destination is below a file: {}", to.display()));
    }
    Ok(())
}

/// `EXDEV`, or `ERROR_NOT_SAME_DEVICE` on Windows.
fn other_disk(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::CrossesDevices
}

/// Renames a workspace file once the server has accepted the move, across disks
/// with a copy. The source goes only after the copy is complete.
pub fn move_file(from: &Path, to: &Path, force: bool) -> Result<(), String> {
    if from == to {
        return Ok(());
    }
    check_move(from, to, force)?;
    let names = format!("{} to {}", from.display(), to.display());
    if let Some(parent) = to.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    match std::fs::rename(from, to) {
        Err(error) if other_disk(&error) => {
            if to.exists() {
                std::fs::remove_file(to)
                    .map_err(|error| format!("remove existing {}: {error}", to.display()))?;
            }
            // Copies the permissions too.
            std::fs::copy(from, to)
                .map_err(|error| format!("copy {names} across filesystems: {error}"))?;
            std::fs::remove_file(from)
                .map_err(|error| format!("copied {names} but could not remove the source: {error}"))
        }
        result => result.map_err(|error| format!("rename {names}: {error}")),
    }
}

/// Where the open file `path`, a depot path, is on this disk. Always below
/// `root`, which came from [`local_root`].
pub fn locate(
    cfg: &Config,
    root: &str,
    path: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<PathBuf, String> {
    if !path.starts_with("//") || !plain(path) {
        return Err("This name cannot be requested safely; use fcc".into());
    }
    let mut local = None;
    crate::query::records(
        cfg,
        "user-fstat",
        &[path],
        "depotFile",
        1,
        cancel,
        proxy,
        &mut |record| local = record["clientFile"].as_str().map(PathBuf::from),
    )?;
    let local = local.ok_or_else(|| format!("{path} has no place in this workspace"))?;
    inside(root, &local)?;
    Ok(local)
}

/// What the user changed in the open file `path`, a depot path, since the
/// revision `rev` such as `#3`. Only reads. `root` came from [`local_root`].
pub fn differences(
    cfg: &Config,
    root: &str,
    path: &str,
    rev: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    use crate::query::{compare, file, Body, MAX_COMPARE};
    use std::{fs, io::Read};
    let local = locate(cfg, root, path, cancel, proxy)?;
    let failed = |error: std::io::Error| format!("{}: {error}", shown(&local));
    // Opening a pipe would wait for ever, and a link is not its target.
    if !fs::symlink_metadata(&local).map_err(failed)?.is_file() {
        return Err(format!("{} is not a plain file", shown(&local)));
    }
    let mut bytes = Vec::new();
    let mut source = fs::File::open(&local)
        .map_err(failed)?
        .take(MAX_COMPARE as u64 + 1);
    source.read_to_end(&mut bytes).map_err(failed)?;
    let new = Body {
        truncated: bytes.len() > MAX_COMPARE,
        bytes,
    };
    let old = file(cfg, &format!("{path}{rev}"), MAX_COMPARE, cancel, proxy)?;
    compare(&old, &new)
}

/// Where this workspace keeps `path`, a depot or client path, whether or not a
/// file is there. The server names the place, so it counts only below the
/// folder `cfg.cwd`, as in a sync.
pub fn mapped(cfg: &Config, path: &str, proxy: Option<&ProxyConfig>) -> Result<PathBuf, String> {
    if path.contains("...") || path.contains('*') {
        return Err(format!("{path} names more than one file"));
    }
    let mut places = Vec::new();
    crate::query::records(
        cfg,
        "user-where",
        &[path],
        "localPath",
        1,
        &CancelToken::new(),
        proxy,
        &mut |record| places.extend(record["localPath"].as_str().map(PathBuf::from)),
    )?;
    let place = match places.as_slice() {
        [place] => place,
        _ => return Err(format!("{path} has no single place in this workspace")),
    };
    under(Path::new(&cfg.cwd), place)
}

/// `path` with its folders resolved, if they stay below `root`. The name itself
/// is kept: a link is renamed, not what it points at.
fn under(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let folder = path.parent().and_then(|folder| folder.to_str());
    folder
        .and_then(|folder| crate::session::safe_local_in(root, folder))
        .and_then(|folder| Some(folder.join(path.file_name()?)))
        .ok_or_else(|| {
            let (path, root) = (shown(path), root.display());
            format!(
                "{path} is not below the current folder {root}; run this from the workspace folder"
            )
        })
}

/// Gives the open file `path`, a depot path, the name `to` on this disk and in
/// the depot. `root` came from [`local_root`]. Never replaces a file and never
/// tries twice. Returns what happened.
pub fn rename(
    cfg: &Config,
    root: &str,
    path: &str,
    to: &Path,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let from = locate(cfg, root, path, cancel, proxy)?;
    let names = [
        request_name(&inside(root, &from)?)?,
        request_name(&inside(root, to)?)?,
    ];
    if names[0] == names[1] {
        return Err("The file has this name already".into());
    }
    check_move(&from, to, false)?;
    let mut cfg = cfg.clone();
    cfg.cwd = root.to_string();
    let (_, said) = run(
        &cfg,
        "user-move",
        &[&names[0], &names[1]],
        true,
        cancel,
        proxy,
    )?;
    let said = said.ok_or("the server gave no answer")?;
    if !said.contains(" - moved from ") {
        return Err(said);
    }
    move_file(&from, to, false).map_err(|error| {
        format!(
            "The server recorded the move, but the file is still in its old place: {error}. \
             Move it by hand, or revert it"
        )
    })?;
    Ok(said)
}

/// Opens new files for add. All must lie below `root`, which came from
/// [`local_root`]; else none is opened. Files the ignore rules exclude are left
/// out. Never tries twice. `seen` counts the opened files while it runs.
///
/// A folder stands for the new files in and below it.
pub fn add(
    cfg: &Config,
    root: &str,
    paths: &[PathBuf],
    change: u32,
    seen: &AtomicUsize,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let folder = Path::new(root);
    let rules = IgnoreRules::load(&crate::config::load_settings(folder), folder);
    let mut names = Vec::new();
    let (mut ignored, mut odd) = (0, 0);
    let mut only_new = false;
    for path in paths {
        let kind = path.symlink_metadata().map(|meta| meta.file_type());
        if kind.as_ref().is_ok_and(|kind| kind.is_dir()) {
            only_new = true;
            let (found, left) = below(root, path, cancel)?;
            odd += left;
            for inside in found {
                let full = folder.join(&inside);
                if rules.is_ignored(&full) {
                    ignored += 1;
                } else if full == cfg.tickets || full == cfg.trust {
                    odd += 1;
                } else if let Ok(name) = request_name(&inside) {
                    names.push(name);
                } else {
                    odd += 1;
                }
            }
            continue;
        }
        let inside = inside(root, path)?;
        if !kind.is_ok_and(|kind| kind.is_file()) {
            let shown = shown(path);
            return Err(format!("{shown} is not a plain file; use fcc add"));
        }
        if rules.is_ignored(&folder.join(&inside)) {
            ignored += 1;
            continue;
        }
        names.push(request_name(&inside)?);
    }
    let ignored = files(ignored, "left out by the ignore rules");
    let odd = files(odd, "left out: hidden, a link or an unusual name");
    if names.is_empty() {
        let left: Vec<String> = [ignored, odd].into_iter().flatten().collect();
        return Err(match left.is_empty() {
            true => "There is no file to add".into(),
            false => left.join(", "),
        });
    }
    if names.len() > MAX_ADDS {
        let n = names.len();
        return Err(format!(
            "{n} files are more than {MAX_ADDS}; choose a smaller folder or use fcc. Nothing added"
        ));
    }
    let mut cfg = cfg.clone();
    cfg.cwd = root.to_string();
    if change > 0 {
        names.splice(0..0, ["-c".to_string(), change.to_string()]);
    }
    let mut ui = Synced::new(seen);
    ui.only_new = only_new;
    let result =
        Session::open_with_proxy_and_cancel_report(&cfg, &mut ui, Some(cancel.clone()), proxy)
            .and_then(|session| session.run_cancellable("user-add", &names));
    let opened = files(seen.load(Ordering::Relaxed), "opened for add");
    let known = files(ui.known, "already in the depot or open");
    let did: Vec<String> = [opened, known, ignored, odd]
        .into_iter()
        .flatten()
        .collect();
    let did = did.join(", ");
    match result {
        Ok(outcome) if (outcome.error && ui.known == 0) || ui.failed > 0 => Err(ui.failure(&did)),
        Ok(_) if did.is_empty() => Err("the server gave no answer".into()),
        Ok(_) => Ok(did),
        Err(failure) => Err(format!(
            "{}. Some files may be open for add; look at the open files",
            failure.message()
        )),
    }
}

/// Runs `action` on one file, named by its full depot path, or for a sync also
/// on a folder that ends in `/...`. Only files below `root`, which came from
/// [`local_root`], can change. Never tries twice. Returns what happened. `seen`
/// counts the files of a sync while it runs.
#[allow(clippy::too_many_arguments)]
pub fn act(
    cfg: &Config,
    root: &str,
    action: Action,
    path: &str,
    seen: &AtomicUsize,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let name = match action {
        Action::Sync => path.strip_suffix("/...").unwrap_or(path),
        _ => path,
    };
    // These would name other files than the one the user looked at.
    if !path.starts_with("//") || !plain(name) {
        return Err("This name cannot be requested safely; use fcc".into());
    }
    let mut cfg = cfg.clone();
    cfg.cwd = root.to_string();
    let func = match action {
        Action::Edit | Action::Delete => {
            // The server also opens a file that was never fetched, or an old
            // copy, whose submit would then undo the newer revisions.
            let mut current = false;
            crate::query::records(
                &cfg,
                "user-fstat",
                &[path],
                "depotFile",
                1,
                cancel,
                proxy,
                &mut |record| {
                    let have = record["haveRev"].as_str();
                    current = have.is_some() && have == record["headRev"].as_str();
                },
            )?;
            if !current {
                return Err(format!(
                    "Your workspace does not have the newest {path}; get the newest first"
                ));
            }
            match action {
                Action::Delete => "user-delete",
                _ => "user-edit",
            }
        }
        Action::Revert => "user-revert",
        Action::Sync => return sync(&cfg, path, seen, cancel, proxy),
    };
    let (_, said) = run(&cfg, func, &[path], true, cancel, proxy)?;
    match said {
        // Some servers do not call this an error.
        Some(said) if said.contains(" - can't ") => Err(said),
        said => said.ok_or_else(|| "the server gave no answer".into()),
    }
}

/// How to settle an open file that someone else submitted meanwhile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolve {
    /// Takes both changes, unless they touch the same lines.
    Merge,
    /// The same, but writes both versions of such lines into the file.
    Mark,
    /// Leaves the file alone. Submitting it undoes the other change.
    Mine,
    /// Replaces the file; the changes of the user are lost.
    Theirs,
}

/// Settles the open file `path`, a depot path. `root` is as for [`act`]. Never
/// tries twice. Returns what happened.
pub fn resolve(
    cfg: &Config,
    root: &str,
    how: Resolve,
    path: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    if !path.starts_with("//") || !plain(path) {
        return Err("This name cannot be requested safely; use fcc".into());
    }
    let mut cfg = cfg.clone();
    cfg.cwd = root.to_string();
    let flag = match how {
        Resolve::Merge => "-am",
        Resolve::Mark => "-af",
        Resolve::Mine => "-ay",
        Resolve::Theirs => "-at",
    };
    let mut lines = Lines::default();
    let args = [flag.to_string(), path.to_string()];
    let session =
        Session::open_with_proxy_and_cancel_report(&cfg, &mut lines, Some(cancel.clone()), proxy)
            .map_err(RunFailure::message)?;
    let outcome = session
        .run_cancellable("user-resolve", &args)
        .map_err(|failure| {
            format!(
                "{}. The server may already have done it; look before trying again",
                failure.message()
            )
        })?;
    if outcome.error {
        let refused = lines
            .refused
            .unwrap_or_else(|| "the server refused the request".into());
        return Err(crate::query::display(&refused));
    }
    // The last line says what became of the file.
    let last = lines.said.last().map(String::as_str).unwrap_or_default();
    let has = |word: &str| last.contains(&format!(" - {word}"));
    if has("resolve skipped.") {
        return Err(
            match lines.said.iter().any(|line| line.starts_with("Non-text")) {
                true => format!("{path} is not text, so both changes cannot be merged; keep one"),
                false => format!(
                    "Both of you changed the same lines of {path}. Nothing changed; \
                 merge with marks, or keep one version"
                ),
            },
        );
    }
    if has("merge from ") {
        Ok(format!(
            "{path} now has both changes; look at it, then submit"
        ))
    } else if has("edit from ") {
        Ok(format!(
            "{path} has both versions between <<<<<<< and >>>>>>>; edit it, then submit"
        ))
    } else if has("copy from ") {
        Ok(format!("{path} is now as submitted by the others"))
    } else if has("ignored ") {
        Ok(format!("{path} stays as it is here"))
    } else {
        let refused = lines.refused.as_deref().map(crate::query::display);
        Err(refused.unwrap_or_else(|| "the server gave no answer".into()))
    }
}

#[derive(Default)]
struct Lines {
    said: Vec<String>,
    refused: Option<String>,
}

impl Ui for Lines {
    fn line(&mut self, text: &str, error: bool) {
        if error {
            self.refused.get_or_insert_with(|| text.to_string());
        } else if self.said.len() < 1000 {
            // One line for each revision that was passed over.
            self.said.push(text.to_string());
        }
    }

    fn text(&mut self, _data: &[u8]) {}

    fn debug(&mut self, _text: &str) {}

    fn password(&mut self, prompt: &str) -> Result<String, String> {
        Reply::default().password(prompt)
    }
}

/// What an integration opens, or would open.
#[derive(Debug, Default)]
pub struct Integrated {
    pub new: usize,
    pub changed: usize,
    pub deleted: usize,
    pub resolve: usize,
    /// The first refusal, or why there is nothing to do.
    pub note: Option<String>,
    /// Files the server refused.
    pub failed: usize,
    /// What the server said about each file, up to a limit.
    pub lines: String,
}

impl Integrated {
    /// How many files of each kind; empty if there are none.
    pub fn count(&self) -> String {
        let parts = [
            files(self.new, "new"),
            files(self.changed, "changed back"),
            files(self.deleted, "deleted"),
            files(self.resolve, "to be resolved"),
            files(self.failed, "refused"),
        ];
        parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
    }
}

impl Ui for Integrated {
    fn line(&mut self, text: &str, error: bool) {
        let text = crate::query::display(text.strip_prefix("fcc: ").unwrap_or(text));
        let what = text.split_once(" - ").map_or("", |(_, what)| what);
        let refused = error || what.contains("can't");
        match what.split_once(" from //") {
            // More about the file before, from undo.
            _ if !error && text.starts_with("... ") => {}
            _ if !refused && what.starts_with("opened for ") => match &what[11..] {
                "integrate" => self.changed += 1,
                "delete" => self.deleted += 1,
                _ => self.new += 1,
            },
            Some((how, _)) if !refused => match how {
                how if how.starts_with("delete") => self.deleted += 1,
                how if how.starts_with("branch") => self.new += 1,
                _ => self.resolve += 1,
            },
            _ => {
                self.failed += usize::from(refused);
                self.note.get_or_insert_with(|| text.clone());
            }
        }
        if self.lines.len() < 1 << 20 {
            self.lines.push_str(&text);
            self.lines.push('\n');
        }
    }

    fn text(&mut self, _data: &[u8]) {}

    fn debug(&mut self, _text: &str) {}

    fn password(&mut self, prompt: &str) -> Result<String, String> {
        Reply::default().password(prompt)
    }
}

/// Opens at `to` what `from` has and `to` never took. Both are files, or both
/// folders that end in `/...`. With `try_only` nothing changes anywhere. `root`
/// is as for [`act`]. Never tries twice.
// ponytail: what is submitted between a trial and the real run is taken along;
// name a changelist in `from` if that matters.
pub fn integrate(
    cfg: &Config,
    root: &str,
    from: &str,
    to: &str,
    try_only: bool,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Integrated, String> {
    let name = |path: &'_ str| path.strip_suffix("/...").unwrap_or(path).to_string();
    let safe = |path: &str| path.starts_with("//") && path.len() > 2 && plain(path);
    if !safe(&name(from)) || !safe(&name(to)) {
        return Err("This name cannot be requested safely; use fcc".into());
    }
    if from.ends_with("/...") != to.ends_with("/...") {
        return Err("A folder goes into a folder and a file into a file".into());
    }
    let mut args = vec![from.to_string(), to.to_string()];
    if try_only {
        args.insert(0, "-n".into());
    }
    open_many(cfg, root, "user-integrate", &args, try_only, cancel, proxy)
}

/// Opens the files of the submitted changelist `number` with what they were
/// before it. Otherwise like [`integrate`].
pub fn undo(
    cfg: &Config,
    root: &str,
    number: &str,
    try_only: bool,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Integrated, String> {
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("This is no changelist number".into());
    }
    let mut args = vec![format!("//...@={number}")];
    if try_only {
        args.insert(0, "-n".into());
    }
    open_many(cfg, root, "user-undo", &args, try_only, cancel, proxy)
}

fn open_many(
    cfg: &Config,
    root: &str,
    func: &str,
    args: &[String],
    try_only: bool,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Integrated, String> {
    let mut cfg = cfg.clone();
    cfg.cwd = root.to_string();
    let mut ui = Integrated::default();
    let outcome =
        Session::open_with_proxy_and_cancel_report(&cfg, &mut ui, Some(cancel.clone()), proxy)
            .map_err(RunFailure::message)?
            .run_cancellable(func, args)
            .map_err(|failure| match try_only {
                true => failure.message(),
                false => format!(
                    "{}. Some files may be open now; look at the open files",
                    failure.message()
                ),
            })?;
    let opened = ui.new + ui.changed + ui.deleted + ui.resolve;
    if opened == 0 || outcome.error || ui.failed > 0 {
        let done = ui.count();
        let note = ui.note.take();
        let note = note.unwrap_or_else(|| "the server gave no answer".into());
        // A trial still shows the rest.
        if !try_only || opened == 0 {
            return Err(match done.is_empty() {
                true => note,
                false => format!("{note} · {done}"),
            });
        }
        ui.note = Some(note);
    }
    Ok(ui)
}

/// What to do with the shelf of a changelist: the copies the server keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shelf {
    /// Shelves the open files. Refused when there is a shelf by now.
    Save,
    /// Shelves the open files in place of the shelf there is.
    Replace,
    /// Opens the shelved files here. Never replaces local work.
    Restore,
    Delete,
}

/// Runs `what` for the numbered changelist `change`. `root` is as for [`act`].
/// Never tries twice. Returns what happened. `seen` counts the files while it
/// runs.
pub fn shelf(
    cfg: &Config,
    root: &str,
    what: Shelf,
    change: u32,
    seen: &AtomicUsize,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    if what == Shelf::Save {
        // ponytail: a shelf made between this and the shelve is still replaced.
        let (changes, summary) = crate::query::changelists(cfg, cancel, proxy)?;
        if summary.truncated {
            return Err("Too much is open to look for an older shelf; use fcc shelve".into());
        }
        if changes.iter().any(|c| c.number == change && c.shelved) {
            return Err("This changelist has a shelf by now; look at the new list".into());
        }
    }
    let number = change.to_string();
    let (func, args) = match what {
        Shelf::Save => ("user-shelve", vec!["-c", &number]),
        // This server always replaces and ignores `-r`; the reference server
        // refuses without it.
        Shelf::Replace => ("user-shelve", vec!["-r", "-c", &number]),
        Shelf::Restore => ("user-unshelve", vec!["-s", &number, "-c", &number]),
        Shelf::Delete => ("user-shelve", vec!["-d", "-c", &number]),
    };
    let args: Vec<String> = args.into_iter().map(String::from).collect();
    let mut cfg = cfg.clone();
    cfg.cwd = root.to_string();
    let mut ui = Synced::new(seen);
    let session =
        Session::open_with_proxy_and_cancel_report(&cfg, &mut ui, Some(cancel.clone()), proxy)
            .map_err(RunFailure::message)?;
    let result = session.run_cancellable(func, &args);
    let restored = files(seen.load(Ordering::Relaxed), "unshelved").map(|done| match ui.resolve {
        0 => done,
        n => format!("{done}, {n} to be resolved"),
    });
    let restored = restored.filter(|_| what == Shelf::Restore);
    match result {
        Ok(outcome) if outcome.error || ui.failed > 0 => {
            Err(ui.failure(&restored.unwrap_or_default()))
        }
        Ok(_) => restored
            .or(ui.last)
            .or(ui.note)
            .ok_or_else(|| "the server gave no answer".into()),
        Err(failure) => Err(format!(
            "{}. The server may already have done it; look before trying again",
            failure.message()
        )),
    }
}

/// A change to the pending changelists. No file on disk is touched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    /// Creates one with this description.
    New(String),
    /// Refused if the changelist has another description by now than the last
    /// one, or a long one and none was given.
    Describe(u32, String, Option<String>),
    /// Refused while it holds open files or a shelf.
    Delete(u32),
    /// Puts an open file, named by its depot path, into this changelist; the
    /// other half of a move goes along. 0 is the default changelist.
    Move(String, u32),
}

/// Never tries twice. Returns what happened.
pub fn edit(
    cfg: &Config,
    what: &Edit,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let ask = |args: &[&str], func| run(cfg, func, args, true, cancel, proxy);
    // The server reports some refusals as if they were not.
    let done = |said: Option<String>, word: &str| match said {
        Some(said) if said.contains(word) && !said.contains(" can't be ") => Ok(said),
        said => Err(said.unwrap_or_else(|| "the server gave no answer".into())),
    };
    let (number, text, read) = match what {
        Edit::Delete(number) => {
            let (_, said) = ask(&["-d", &number.to_string()], "user-change")?;
            return done(said, " deleted.");
        }
        Edit::Move(path, change) => {
            if !path.starts_with("//") || !plain(path) {
                return Err("This name cannot be requested safely; use fcc".into());
            }
            let change = match change {
                0 => "default".to_string(),
                n => n.to_string(),
            };
            let (_, said) = ask(&["-c", &change, path], "user-reopen")?;
            return done(said, " - reopened");
        }
        Edit::New(text) => (None, text, None),
        Edit::Describe(number, text, read) => (Some(number.to_string()), text, read.as_ref()),
    };
    let form = pending_form(cfg, number.as_deref(), cancel, proxy)?;
    if let Some(number) = &number {
        let stored = description(&form);
        match read {
            Some(read) if *read != stored.join("\n") => {
                return Err(format!(
                    "Changelist {number} has another description by now; read it again"
                ))
            }
            None if stored.len() > 1 => {
                return Err(format!(
                    "The description of changelist {number} has several lines, which would be \
                     lost; read it first"
                ))
            }
            _ => {}
        }
    }
    let mut cfg = cfg.clone();
    let text: Vec<String> = text.lines().map(str::to_string).collect();
    let mut form = replace(&form, "Description", &text, true);
    if number.is_none() {
        // The form lists the files of the default changelist, to be taken along.
        form = replace(&form, "Files", &[], true);
    }
    cfg.input_spec = Some(form);
    let (_, said) = run(&cfg, "user-change", &["-i"], true, cancel, proxy)?;
    match number {
        Some(number) => Ok(format!("Description of changelist {number} saved")),
        None => done(said, " created"),
    }
}

/// Who made a changelist, when, and its whole description, to be read.
pub fn show_change(
    cfg: &Config,
    number: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let (outcome, _) = run(cfg, "user-change", &["-o", number], false, cancel, proxy)?;
    let form = without_help(&outcome.spec.ok_or("the server sent no changelist form")?);
    if values(&form, "Change") != [number] {
        return Err(format!("Changelist {number} is gone"));
    }
    let [user, client, date] = ["User", "Client", "Date"].map(|name| values(&form, name).join(" "));
    let text = description(&form).join("\n");
    Ok(format!("{user}@{client} on {date}\n\n{text}\n"))
}

/// The form of a pending changelist, or of a new one, without the help.
fn pending_form(
    cfg: &Config,
    number: Option<&str>,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let mut args = vec!["-o"];
    args.extend(number);
    let (outcome, _) = run(cfg, "user-change", &args, false, cancel, proxy)?;
    let form = outcome.spec.ok_or("the server sent no changelist form")?;
    let form = without_help(&form);
    // Older ForceCraft servers put no tab before the later lines of a
    // description, and saving such a form would lose them.
    // ponytail: such a line that looks like a field, "Note: x", is not noticed.
    let loose = |line: &str| !line.is_empty() && !line.starts_with([' ', '\t']);
    if form.lines().any(|line| loose(line) && key(line).is_none()) {
        return Err("This server is too old to edit a description of several lines".into());
    }
    if let Some(number) = number {
        let status = values(&form, "Status").join(" ");
        if values(&form, "Change") != [number] || !matches!(&*status, "pending" | "shelved") {
            return Err(format!("Changelist {number} is not pending any more"));
        }
    }
    Ok(form)
}

/// The whole description of a pending changelist, to be edited.
pub fn read_description(
    cfg: &Config,
    change: u32,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let form = pending_form(cfg, Some(&change.to_string()), cancel, proxy)?;
    Ok(description(&form).join("\n"))
}

/// The form to save for `edited`, which names a changelist and has its new
/// `Description`, its new `Files`, or both. All else stays as it is stored: some
/// servers drop the files and jobs that a form leaves out. A new changelist is
/// returned as given.
pub fn change_form(
    cfg: &Config,
    edited: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let number = values(edited, "Change").join(" ");
    if number.parse::<u32>().is_err() {
        return Ok(edited.to_string());
    }
    let (outcome, _) = run(cfg, "user-change", &["-o", &number], false, cancel, proxy)?;
    let form = outcome.spec.ok_or("the server sent no changelist form")?;
    let mut form = without_help(&form);
    if values(&form, "Change") != [&*number] {
        return Err(format!("Changelist {number} is gone"));
    }
    let lines: Vec<&str> = edited.lines().collect();
    for name in ["Description", "Files"] {
        if block(&lines, name).is_some() {
            let new = match name {
                "Description" => description(edited),
                _ => values(edited, name),
            };
            form = replace(&form, name, &new, true);
        }
    }
    Ok(form)
}

/// One changelist as the user saw it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submission {
    /// 0 is the default changelist.
    pub change: u32,
    /// Empty keeps the description the changelist has.
    pub description: String,
    /// Depot path and action of each open file.
    pub files: Vec<(String, String)>,
}

struct Submitted<'a> {
    seen: &'a AtomicUsize,
    done: Option<String>,
    refused: Option<String>,
}

impl Ui for Submitted<'_> {
    fn line(&mut self, text: &str, error: bool) {
        let shown = crate::query::display(text.strip_prefix("fcc: ").unwrap_or(text));
        // This line names the file; the errors after it do not.
        if error || text.contains(" - must resolve ") {
            self.refused.get_or_insert(shown);
        } else if text.starts_with("Change ") && text.ends_with(" submitted.") {
            self.done = Some(shown);
        } else if text.contains(" //") {
            self.seen.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn text(&mut self, _data: &[u8]) {}

    fn debug(&mut self, _text: &str) {}

    fn password(&mut self, prompt: &str) -> Result<String, String> {
        Reply::default().password(prompt)
    }
}

/// Submits `what`, or nothing when its changelist holds other files by now.
/// `root` is as for [`act`]. Never tries twice. Returns the server's answer, or
/// [`net::CANCELLED`] if it was stopped before anything was submitted. `seen`
/// counts the files while it runs.
///
/// ponytail: a file opened between the check and the submit still goes along.
/// Closing that gap needs a file list the server checks.
pub fn submit(
    cfg: &Config,
    root: &str,
    what: &Submission,
    seen: &AtomicUsize,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let (changes, summary) = crate::query::changelists(cfg, cancel, proxy)?;
    if summary.truncated {
        return Err("Too many open files to check them all; use fcc submit".into());
    }
    let change = changes.into_iter().find(|c| c.number == what.change);
    let (stored, mut now) = change.map_or_else(Default::default, |change| {
        let files = change.files.into_iter().map(|f| (f.path, f.action));
        (change.description, files.collect::<Vec<_>>())
    });
    let mut shown = what.files.clone();
    now.sort();
    shown.sort();
    if now != shown || now.is_empty() {
        return Err("Other files are open by now. Nothing submitted; look at the new list".into());
    }
    let text = what.description.trim();
    if text.is_empty() && stored.is_empty() {
        return Err("Enter a description first".into());
    }
    let mut args = Vec::new();
    if what.change > 0 {
        args.extend(["-c".to_string(), what.change.to_string()]);
    }
    let mut cfg = cfg.clone();
    if what.change > 0 && !text.is_empty() && text != stored.trim() {
        // Not every server takes a description for a numbered changelist.
        let text = text.replace('\n', "\n\t");
        let edited = format!("Change:\t{}\n\nDescription:\n\t{text}\n", what.change);
        cfg.input_spec = Some(change_form(&cfg, &edited, cancel, proxy)?);
        run(&cfg, "user-change", &["-i"], true, cancel, proxy)?;
        cfg.input_spec = None;
    } else if what.change == 0 && !text.is_empty() {
        args.extend(["-d".to_string(), text.to_string()]);
    }
    cfg.cwd = root.to_string();
    let mut ui = Submitted {
        seen,
        done: None,
        refused: None,
    };
    let session =
        Session::open_with_proxy_and_cancel_report(&cfg, &mut ui, Some(cancel.clone()), proxy)
            .map_err(RunFailure::message)?;
    let result = session.run_cancellable("user-submit", &args);
    const LOOK: &str = "The server may already have submitted it; look before trying again";
    match (result, ui.done, ui.refused) {
        (_, Some(done), None) => Ok(done),
        (_, Some(done), Some(refused)) => Err(format!("{done} {refused}")),
        (Ok(outcome), None, refused) if outcome.error || refused.is_some() => {
            let refused = refused.unwrap_or_else(|| "The server refused the request".into());
            let refused = refused.trim_end_matches('.');
            Err(format!("{refused}. Nothing submitted"))
        }
        (Err(RunFailure::Cancelled(report)), ..) if !report.may_have_committed() => {
            Err(net::cancelled_message())
        }
        (Err(failure), ..) => Err(format!("{}. {LOOK}", failure.message())),
        (Ok(_), ..) => Err(format!("The server gave no answer. {LOOK}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::ResolvedConnection;
    use crate::net::{ServerAddr, TicketStoreMode};
    use crate::protocol::{decode, encode, Message};
    use std::collections::BTreeMap;
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};
    use std::thread::JoinHandle;

    const STORED: &str = "# Help.\n#\n#  View:  text\n\nClient:\tws\n\n\
        Update:\t2026/12/30 10:00:00\n\nAccess:\t2026/12/30 10:00:00\n\n\
        Owner:\tann\n\nHost:\tpc\n\nDescription:\n\tFirst.\n\n\tSecond.\n\n\
        Root:\t/home/ann/ws\n\nOptions:\tallwrite clobber\n\nFuture:\tkept\n\n\
        View:\n\t//depot/...\t//ws/...\n\t-//depot/x/... //ws/x/...\n";

    #[test]
    fn a_form_keeps_what_the_editor_does_not_know() {
        let mut spec = Spec::parse(STORED, "ws").unwrap();
        assert!(spec.exists);
        assert_eq!(spec.description, ["First.", "", "Second."]);
        assert_eq!(spec.view[0], "//depot/... //ws/...");
        // Untouched fields keep every byte; only the help is gone.
        assert_eq!(spec.render(), STORED[STORED.find("Client:").unwrap()..]);

        spec.root = " /srv/ws ".into();
        spec.host.clear();
        spec.view.push(String::new());
        spec.view
            .push("\"//depot/a b/...\" \"//ws/a b/...\"".into());
        spec.check("ws").unwrap();
        let text = spec.render();
        assert!(!text.contains("Host:"), "{text}");
        for part in [
            "Root:\t/srv/ws\n",
            "Options:\tallwrite clobber\n",
            "Future:\tkept\n",
            "\tFirst.\n\n\tSecond.\n",
            "\t\"//depot/a b/...\" \"//ws/a b/...\"\n",
        ] {
            assert!(text.contains(part), "{part:?} missing from {text}");
        }
        let again = Spec::parse(&text, "ws").unwrap();
        assert_eq!((again.view.len(), &*again.root), (3, "/srv/ws"));

        // A template has no root to accept unseen, and names must match.
        let new = STORED.replace("Update:\t2026/12/30 10:00:00\n", "");
        let new = Spec::parse(&new, "ws").unwrap();
        assert!(!new.exists && new.root.is_empty() && new.check("ws").is_err());
        assert!(Spec::parse(STORED, "WS").is_err());
    }

    #[test]
    fn unusable_fields_are_refused() {
        let good = Spec::parse(STORED, "ws").unwrap();
        for line in [
            "//depot/...",
            "depot/... //ws/...",
            "//depot/... //other/...",
            "//depot/... //ws/... more",
            "\"//depot/... //ws/...",
            "//depot/... //ws/a\nOwner:\tbob",
            "",
            "# note",
        ] {
            let mut spec = good.clone();
            spec.view = vec![line.into()];
            assert!(spec.check("ws").is_err(), "{line:?}");
            spec.stream = "//depot/main".into();
            assert_eq!(spec.check("ws").is_err(), line.contains('\n'), "{line:?}");
        }
        let mut spec = good;
        spec.root = " ".into();
        assert!(spec.check("ws").is_err());
    }

    fn config(port: u16) -> Config {
        let missing = std::path::PathBuf::from("/nonexistent/forcecraft-workspace-test");
        Config {
            addr: ServerAddr::parse(&format!("127.0.0.1:{port}")).unwrap(),
            user: "ann".into(),
            client: "ws".into(),
            tickets: missing.clone(),
            trust: missing,
            ticket_store: TicketStoreMode::File,
            ca_file: None,
            ..ResolvedConnection::resolve_ticket_only(&BTreeMap::new())
                .unwrap()
                .into_read_only_config()
                .unwrap()
        }
    }

    fn send(stream: &mut TcpStream, fields: &[(&str, &str)]) {
        let mut msg = Message::new();
        for (key, value) in fields {
            msg.put(*key, *value);
        }
        // The client may already have hung up.
        let _ = stream.write_all(&encode(&msg));
    }

    type Step = fn(&Message, &mut TcpStream);

    /// Answers one connection per step.
    fn serve(steps: Vec<Step>) -> (u16, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for step in steps {
                let (mut stream, _) = listener.accept().unwrap();
                decode(&mut stream).unwrap().unwrap();
                send(&mut stream, &[("func", "protocol")]);
                let command = decode(&mut stream).unwrap().unwrap();
                assert_eq!(command.get_str("client"), Some("ws"));
                step(&command, &mut stream);
                send(&mut stream, &[("func", "release")]);
                let _ = decode(&mut stream);
            }
        });
        (port, server)
    }

    fn stored(command: &Message, stream: &mut TcpStream) {
        assert_eq!(command.func(), Some("user-client"));
        assert_eq!(command.args(), [&b"-o"[..], b"ws"]);
        send(stream, &[("data", STORED), ("func", "client-OutputData")]);
    }

    fn ask_for_form(command: &Message, stream: &mut TcpStream) -> String {
        assert_eq!(command.func(), Some("user-client"));
        assert_eq!(command.args(), [&b"-i"[..]]);
        send(
            stream,
            &[
                ("confirm", "dm-UpdateClientSpec"),
                ("func", "client-InputData"),
            ],
        );
        let form = decode(stream).unwrap().unwrap();
        assert_eq!(form.func(), Some("dm-UpdateClientSpec"));
        form.get_str("data").unwrap().to_string()
    }

    fn say(stream: &mut TcpStream, code: &str, text: &str) {
        let fields = [("code0", code), ("fmt0", text), ("func", "client-Message")];
        send(stream, &fields);
    }

    #[test]
    fn only_a_plain_label_is_asked_for() {
        for name in ["12", "a@1", "a#1", "a*", "=5", "-d", "a,b", "a...", ""] {
            assert!(label_mark(name).is_err(), "{name}");
        }
        assert_eq!(label_mark("rel 1/x").unwrap(), "@rel 1/x");
    }

    #[test]
    fn a_save_checks_the_stored_version_first() {
        let cancel = CancelToken::new();
        let (port, server) = serve(vec![stored, stored, |command, stream| {
            let form = ask_for_form(command, stream);
            assert!(form.contains("Root:\t/srv/ws\n") && !form.contains('#'));
            say(stream, "301996258", "Client ws saved.");
        }]);
        let cfg = config(port);
        let mut spec = read(&cfg, &cancel, None).unwrap();
        spec.root = "/srv/ws".into();
        assert_eq!(
            save(&cfg, &spec, &cancel, None).unwrap(),
            "Client ws saved."
        );
        server.join().unwrap();

        // No third connection: a changed workspace is never written.
        let (port, server) = serve(vec![stored, |_, stream| {
            let changed = STORED.replace("Owner:\tann", "Owner:\tbob");
            send(stream, &[("data", &changed), ("func", "client-OutputData")]);
        }]);
        let cfg = config(port);
        let spec = read(&cfg, &cancel, None).unwrap();
        let error = save(&cfg, &spec, &cancel, None).unwrap_err();
        assert!(error.contains("Nothing saved"), "{error}");
        server.join().unwrap();
    }

    fn fstat(stream: &mut TcpStream, revs: &[(&str, &str)]) {
        let mut fields = vec![("depotFile", "//depot/a"), ("func", "client-FstatInfo")];
        fields.extend(revs);
        send(stream, &fields);
    }

    #[test]
    fn a_rename_is_checked_on_disk_before_the_server_hears_of_it() {
        fn at_a(command: &Message, stream: &mut TcpStream) {
            assert_eq!(command.func(), Some("user-fstat"));
            let base = std::env::temp_dir().canonicalize().unwrap();
            let local = base.join(format!("fc-rename-{}/ws/a", std::process::id()));
            let fields = [
                ("depotFile", "//depot/a"),
                ("clientFile", local.to_str().unwrap()),
                ("func", "client-FstatInfo"),
            ];
            send(stream, &fields);
        }
        fn moves(command: &Message, stream: &mut TcpStream) {
            assert_eq!(command.func(), Some("user-move"));
            assert_eq!(command.args(), [&b"./a"[..], b"./sub/-x"]);
            say(
                stream,
                "335550951",
                "//depot/sub/-x#1 - moved from //depot/a#1",
            );
        }
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-rename-{}", std::process::id()));
        let ws = base.join("ws");
        for folder in ["ws/sub", "other"] {
            std::fs::create_dir_all(base.join(folder)).unwrap();
        }
        std::fs::write(ws.join("a"), "work").unwrap();
        std::fs::write(ws.join("mine"), "precious").unwrap();
        let rename = |to: PathBuf, steps: Vec<Step>| {
            let (port, server) = serve(steps);
            let root = ws.to_str().unwrap();
            let cancel = CancelToken::new();
            let said = rename(&config(port), root, "//depot/a", &to, &cancel, None);
            server.join().unwrap();
            said
        };
        for (to, why) in [
            (ws.join("mine"), "already exists"),
            (ws.join("sub"), "already exists"),
            (ws.join("a"), "this name already"),
            (ws.join("b@1"), "safely"),
            (base.join("other/x"), "not in the workspace"),
        ] {
            let said = rename(to, vec![at_a]).unwrap_err();
            assert!(said.contains(why), "{said}");
        }
        // The server refuses: the file stays.
        let refuse: Step = |_, stream| say(stream, "805379477", "can't move");
        assert!(rename(ws.join("sub/x"), vec![at_a, refuse]).is_err());
        assert_eq!(std::fs::read(ws.join("a")).unwrap(), b"work");

        rename(ws.join("sub/-x"), vec![at_a, moves]).unwrap();
        assert_eq!(std::fs::read(ws.join("sub/-x")).unwrap(), b"work");
        assert_eq!(std::fs::read(ws.join("mine")).unwrap(), b"precious");
        assert!(!ws.join("a").exists());
        let said = rename(ws.join("y"), vec![at_a]).unwrap_err();
        assert!(said.contains("source file not found"), "{said}");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_place_the_server_names_counts_only_below_the_current_folder() {
        fn answer(command: &Message, stream: &mut TcpStream) {
            assert_eq!(command.func(), Some("user-where"));
            let base = std::env::temp_dir().canonicalize().unwrap();
            let base = base.join(format!("fc-mapped-{}", std::process::id()));
            let name = std::str::from_utf8(&command.args()[0]).unwrap();
            let local = format!("{}/{}", base.display(), name.trim_start_matches("//depot/"));
            let fields = [
                ("code0", "335550828"),
                ("fmt0", "%depotFile% %clientFile% %localPath%"),
                ("depotFile", name),
                ("clientFile", "//ws/a"),
                ("localPath", &local),
                ("func", "client-Message"),
            ];
            send(stream, &fields);
        }
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-mapped-{}", std::process::id()));
        std::fs::create_dir_all(base.join("ws")).unwrap();
        std::fs::create_dir_all(base.join("other")).unwrap();
        let place = |name: &str| {
            let (port, server) = serve(vec![answer]);
            let mut cfg = config(port);
            cfg.cwd = base.join("ws").to_str().unwrap().into();
            let place = mapped(&cfg, &format!("//depot/{name}"), None);
            server.join().unwrap();
            place
        };
        for name in ["ws/a", "ws/new/deep/a"] {
            assert_eq!(place(name).unwrap(), base.join(name));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(base.join("other"), base.join("ws/out")).unwrap();
            symlink("a", base.join("ws/link")).unwrap();
            // The link itself, not what it points at.
            assert_eq!(place("ws/link").unwrap(), base.join("ws/link"));
            assert!(place("ws/out/a").is_err());
        }
        for name in ["other/a", "ws/../other/a", "ws/..", "ws"] {
            let said = place(name).unwrap_err();
            assert!(said.contains("not below the current folder"), "{said}");
        }
        let said = mapped(&config(1), "//depot/...", None).unwrap_err();
        assert!(said.contains("more than one file"), "{said}");
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_changelist_form_keeps_files_and_jobs() {
        let edit = |edited: &str| {
            let (port, server) = serve(vec![|command: &Message, stream: &mut TcpStream| {
                assert_eq!(command.args(), [&b"-o"[..], b"7"]);
                let form = "# Help.\n\nChange:\t7\n\nStatus:\tpending\n\nDescription:\n\told\n\n\
                    Jobs:\n\tjob1\t# x\n\nFiles:\n\t//depot/a\t# edit\n\t//depot/b\t# add\n";
                send(stream, &[("data", form), ("func", "client-OutputData")]);
            }]);
            let form = change_form(&config(port), edited, &CancelToken::new(), None);
            server.join().unwrap();
            form.unwrap()
        };
        let form = edit("Change:\t7\n\nStatus:\tnew\n\nDescription:\n\tnew\n\t\n\ttext\n");
        assert!(
            form.contains("\tnew\n\t\n\ttext\n") && !form.contains("old"),
            "{form}"
        );
        assert!(
            form.contains("Status:\tpending\n") && form.contains("\tjob1"),
            "{form}"
        );
        assert!(
            form.contains("//depot/a") && form.contains("//depot/b"),
            "{form}"
        );
        let form = edit("Change:\t7\n\nDescription:\n\tnew\n\nFiles:\n\t//depot/b\n");
        assert!(
            !form.contains("//depot/a") && form.contains("//depot/b"),
            "{form}"
        );
        assert!(form.contains("\tjob1"), "{form}");
        let new = "Change:\tnew\n\nDescription:\n\tx\n";
        let cancel = CancelToken::new();
        assert_eq!(change_form(&config(1), new, &cancel, None).unwrap(), new);
    }

    #[test]
    fn a_changelist_edit_keeps_what_it_was_not_asked_to_change() {
        fn form(stream: &mut TcpStream, number: &str, status: &str, text: &str) {
            let form = format!(
                "# Help\n\nChange:\t{number}\n\nStatus:\t{status}\n\n\
                 Description:\n\t{text}\n\nFiles:\n\t//depot/a\t# edit\n"
            );
            send(stream, &[("data", &form), ("func", "client-OutputData")]);
        }
        fn saved(command: &Message, stream: &mut TcpStream) -> String {
            assert_eq!(command.func(), Some("user-change"));
            assert_eq!(command.args(), [&b"-i"[..]]);
            let ask = [
                ("confirm", "dm-UpdateChangeSpec"),
                ("func", "client-InputData"),
            ];
            send(stream, &ask);
            let form = decode(stream).unwrap().unwrap();
            form.get_str("data").unwrap().to_string()
        }
        let try_it = |what: Edit, steps: Vec<Step>| {
            let (port, server) = serve(steps);
            let said = edit(&config(port), &what, &CancelToken::new(), None);
            server.join().unwrap();
            said
        };
        let said = try_it(
            Edit::New("fix it".into()),
            vec![
                |command, stream| {
                    assert_eq!(command.args(), [&b"-o"[..]]);
                    form(stream, "new", "new", "<enter description here>");
                },
                |command, stream| {
                    let form = saved(command, stream);
                    assert!(form.starts_with("Change:\tnew\n"), "{form}");
                    assert!(form.contains("Description:\n\tfix it\n"), "{form}");
                    // The files of the default changelist stay there.
                    assert!(!form.contains("//depot/a"), "{form}");
                    say(stream, "318773448", "Change 8 created.");
                },
            ],
        );
        assert_eq!(said.unwrap(), "Change 8 created.");
        let said = try_it(
            Edit::Describe(7, "new text\n\n  more".into(), Some("old".into())),
            vec![
                |command, stream| {
                    assert_eq!(command.args(), [&b"-o"[..], b"7"]);
                    form(stream, "7", "pending", "old");
                },
                |command, stream| {
                    let form = saved(command, stream);
                    assert!(form.contains("\tnew text\n\t\n\t  more\n") && !form.contains("old"));
                    assert!(form.contains("//depot/a\t# edit"), "{form}");
                    say(stream, "318773448", "Change 7 created.");
                },
            ],
        );
        assert_eq!(said.unwrap(), "Description of changelist 7 saved");
        // Neither a submitted changelist nor a longer text is overwritten.
        let steps: [(Step, Option<&str>, &str); 4] = [
            (
                |_, s| form(s, "7", "pending", "a\n\nb"),
                Some("a"),
                "too old",
            ),
            (|_, s| form(s, "7", "submitted", "old"), None, "not pending"),
            (
                |_, s| form(s, "7", "pending", "a\n\tb"),
                None,
                "several lines",
            ),
            (
                |_, s| form(s, "7", "pending", "a\n\tb"),
                Some("a"),
                "by now",
            ),
        ];
        let long = |_: &Message, s: &mut TcpStream| form(s, "7", "pending", "a\n\t\n\t  b");
        let (port, server) = serve(vec![long]);
        let read = read_description(&config(port), 7, &CancelToken::new(), None);
        assert_eq!(read.unwrap(), "a\n\n  b");
        server.join().unwrap();
        for (step, read, why) in steps {
            let edit = Edit::Describe(7, "x".into(), read.map(str::to_string));
            let said = try_it(edit, vec![step]);
            assert!(said.unwrap_err().contains(why));
        }
        // The server sends this refusal like any other answer.
        let said = try_it(
            Edit::Delete(7),
            vec![|command, stream| {
                assert_eq!(command.args(), [&b"-d"[..], b"7"]);
                let said = "Change 7 has 1 open file(s) associated with it and can't be deleted.";
                say(stream, "301996234", said);
            }],
        );
        assert!(said.unwrap_err().contains("open file"));
        let said = try_it(
            Edit::Move("//depot/a".into(), 0),
            vec![|command, stream| {
                assert_eq!(command.func(), Some("user-reopen"));
                assert_eq!(command.args(), [&b"-c"[..], b"default", b"//depot/a"]);
                say(stream, "318773544", "//depot/a#1 - nothing changed");
            }],
        );
        assert!(said.is_err());
        let said = try_it(Edit::Move("//depot/...".into(), 7), vec![]);
        assert!(said.unwrap_err().contains("safely"));
    }

    #[test]
    fn an_integration_is_tried_before_it_is_done() {
        let try_it = |from: &str, to: &str, try_only, steps: Vec<Step>| {
            let (port, server) = serve(steps);
            let cancel = CancelToken::new();
            let said = integrate(&config(port), "/w", from, to, try_only, &cancel, None);
            server.join().unwrap();
            said
        };
        let some: Step = |command, stream| {
            assert_eq!(command.func(), Some("user-integrate"));
            assert_eq!(command.args().last().unwrap(), b"//depot/r/...");
            assert_eq!(command.args().len(), 3);
            for text in [
                "//depot/r/a#1 - branch/sync from //depot/m/a#1",
                "//depot/r/b#1 - delete from //depot/m/b#2",
                "//depot/r/c#1 - integrate from //depot/m/c#2",
                "//depot/r/d - can't integrate from //depot/m/d#1",
            ] {
                say(stream, "318773544", text);
            }
        };
        let said = try_it("//depot/m/...", "//depot/r/...", true, vec![some]).unwrap();
        assert_eq!(
            said.count(),
            "1 file new, 1 file deleted, 1 file to be resolved, 1 file refused"
        );
        assert_eq!(said.lines.lines().count(), 4);
        assert!(said.note.unwrap().contains("r/d - can't"));
        let none: Step = |command, stream| {
            assert_eq!(command.args(), [b"//depot/m/a", b"//depot/r/a"]);
            let text = "//depot/m/a - all revision(s) already integrated.";
            say(stream, "318773544", text);
        };
        let said = try_it("//depot/m/a", "//depot/r/a", false, vec![none]);
        assert!(said.unwrap_err().contains("already integrated"));
        for (from, to) in [
            ("//depot/m/...", "//depot/r/a"),
            ("//depot/m/a#1", "//depot/r/a"),
            ("-f", "//depot/r/a"),
            ("//depot/m/...", "//..."),
        ] {
            assert!(try_it(from, to, false, vec![]).is_err(), "{from} {to}");
        }
    }

    /// Unanswered, the server opens nothing, although it said so before.
    #[test]
    fn an_undo_is_confirmed_to_the_server() {
        let (port, server) = serve(vec![|_, stream| {
            say(stream, "318773544", "//depot/a#2 - opened for integrate");
            let ask = [
                ("handle", "undo"),
                ("confirm", "server-UndoFile"),
                ("func", "client-Ack"),
            ];
            send(stream, &ask);
            assert_eq!(
                decode(stream).unwrap().unwrap().func(),
                Some("server-UndoFile")
            );
        }]);
        let said = undo(&config(port), "/w", "7", false, &CancelToken::new(), None);
        server.join().unwrap();
        assert_eq!(said.unwrap().changed, 1);
    }

    #[test]
    fn an_undo_counts_what_goes_back() {
        let (port, server) = serve(vec![|command, stream| {
            assert_eq!(command.func(), Some("user-undo"));
            assert_eq!(command.args(), [&b"-n"[..], b"//...@=7"]);
            for text in [
                "//depot/a#2 - opened for integrate",
                "... undid //depot/a#2",
                "//depot/b#2 - opened for branch",
                "... branch from //depot/b#1",
                "//depot/m#2 - opened for move/add",
                "... moved from/undid //depot/n#1",
                "//depot/x#1 - opened for delete",
            ] {
                say(stream, "318773544", text);
            }
        }]);
        let cancel = CancelToken::new();
        let said = undo(&config(port), "/w", "7", true, &cancel, None).unwrap();
        server.join().unwrap();
        assert_eq!(
            said.count(),
            "2 files new, 1 file changed back, 1 file deleted"
        );
        assert_eq!((said.lines.lines().count(), said.note), (7, None));
        assert!(undo(&config(port), "/w", "7,9", true, &cancel, None).is_err());
    }

    #[test]
    fn a_file_action_names_one_file_and_needs_a_real_folder() {
        let (cancel, seen) = (CancelToken::new(), AtomicUsize::new(0));
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-act-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let mut spec = Spec::parse(STORED, "ws").unwrap();
        spec.root = base.to_str().unwrap().into();
        let root = local_root(&spec, "PC").unwrap();
        assert!(local_root(&spec, "laptop").is_err());
        let home = net::home_file("");
        for bad in ["", ".", "/", "/nonexistent/fc", home.to_str().unwrap()] {
            spec.root = bad.into();
            assert!(local_root(&spec, "pc").is_err(), "{bad:?}");
        }

        for bad in ["//depot/...", "//depot/a*", "//depot/a#1", "a.txt", "-a"] {
            let error = act(&config(1), &root, Action::Revert, bad, &seen, &cancel, None);
            assert!(error.unwrap_err().contains("safely"), "{bad}");
        }

        // Never fetched, or an old copy: the file is never opened.
        let steps: [Step; 2] = [
            |_, stream| fstat(stream, &[("headRev", "2")]),
            |_, stream| fstat(stream, &[("headRev", "2"), ("haveRev", "1")]),
        ];
        for step in steps {
            let (port, server) = serve(vec![step]);
            let error = act(
                &config(port),
                &root,
                Action::Edit,
                "//depot/a",
                &seen,
                &cancel,
                None,
            );
            assert!(error.unwrap_err().contains("get the newest"));
            server.join().unwrap();
        }

        // The server did its part, but wants to write outside the folder.
        let (port, server) = serve(vec![|command, stream| {
            assert_eq!(command.func(), Some("user-revert"));
            assert_eq!(command.args(), [&b"//depot/a"[..]]);
            say(stream, "318773544", "//depot/a#1 - was edit, reverted");
            let open = [
                ("path", "/etc/passwd"),
                ("handle", "h"),
                ("func", "client-OpenFile"),
            ];
            send(stream, &open);
        }]);
        let error = act(
            &config(port),
            &root,
            Action::Revert,
            "//depot/a",
            &seen,
            &cancel,
            None,
        );
        let error = error.unwrap_err();
        assert!(
            error.contains("refusing") && error.contains("reverted"),
            "{error}"
        );
        server.join().unwrap();
        std::fs::remove_dir(&base).unwrap();
    }

    #[test]
    fn an_add_takes_only_new_files_of_the_workspace() {
        let cancel = CancelToken::new();
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-add-{}", std::process::id()));
        std::fs::create_dir_all(base.join("ws/sub")).unwrap();
        std::fs::create_dir_all(base.join("ws/.git")).unwrap();
        for name in ["out", "ws/-n", "ws/sub/b c", "ws/x.log", "ws/a#1"] {
            std::fs::write(base.join(name), "new").unwrap();
        }
        std::fs::write(base.join("ws/.p4ignore"), "*.log\n").unwrap();
        let root = base.join("ws");
        let add = |port, names: &[&str]| {
            let seen = AtomicUsize::new(0);
            let paths: Vec<PathBuf> = names.iter().map(|name| base.join(name)).collect();
            let root = root.to_str().unwrap();
            super::add(&config(port), root, &paths, 7, &seen, &cancel, None)
        };
        // Nobody listens there: these are refused before a request.
        for (bad, why) in [
            ("out", "is not in the workspace"),
            ("ws/../out", "is not in the workspace"),
            ("ws/gone", "not a plain file"),
            ("ws/a#1", "safely"),
            ("ws/x.log", "1 file left out"),
        ] {
            let error = add(1, &["ws/-n", bad][usize::from(bad == "ws/x.log")..]);
            assert!(
                error.as_ref().unwrap_err().contains(why),
                "{bad}: {error:?}"
            );
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(base.join("out"), base.join("ws/link")).unwrap();
            std::os::unix::fs::symlink(&base, base.join("ws/dir")).unwrap();
            assert!(add(1, &["ws/link"])
                .unwrap_err()
                .contains("not a plain file"));
            assert!(add(1, &["ws/dir/out"]).unwrap_err().contains("is not in"));
            assert!(add(1, &["ws/dir"]).unwrap_err().contains("not a plain"));
        }
        assert!(add(1, &["."]).unwrap_err().contains("is not in"));
        assert!(add(1, &["ws/.git"]).unwrap_err().contains("no file to add"));

        let (port, server) = serve(vec![
            |command, stream| {
                assert_eq!(command.func(), Some("user-add"));
                assert_eq!(command.args(), [&b"-c"[..], b"7", b"./-n", b"./sub/b c"]);
                say(stream, "318773544", "//depot/-n#1 - opened for add");
                say(stream, "318773544", "//depot/sub/b c#1 - opened for add");
            },
            |_, stream| {
                say(stream, "318773544", "//depot/-n#1 - opened for add");
                say(
                    stream,
                    "805379477",
                    "//depot/sub/b c - can't add existing file",
                );
            },
        ]);
        let all = ["ws/-n", "ws/sub/b c", "ws/x.log"];
        assert_eq!(
            add(port, &all).unwrap(),
            "2 files opened for add, 1 file left out by the ignore rules"
        );
        assert_eq!(
            add(port, &all[..2]).unwrap_err(),
            "//depot/sub/b c - can't add existing file · 1 file opened for add"
        );
        server.join().unwrap();

        // A folder: only what is new counts, and the rest is said.
        std::fs::create_dir_all(base.join("ws/sub/deep")).unwrap();
        for name in ["ws/sub/deep/z", "ws/sub/k", "ws/sub/y.log", "ws/sub/.env"] {
            std::fs::write(base.join(name), "new").unwrap();
        }
        let answer: Step = |command, stream| {
            let names = [&b"-c"[..], b"7", b"./sub/b c", b"./sub/deep/z", b"./sub/k"];
            assert_eq!(command.args(), names);
            say(stream, "318773544", "//depot/sub/b c#1 - opened for add");
            let open = "//depot/sub/deep/z - can't add (already opened for edit)";
            say(stream, "805379477", open);
            let there = "//depot/sub/k - can't add existing file";
            say(stream, "805379477", there);
        };
        let (port, server) = serve(vec![answer, |command, stream| {
            assert_eq!(command.args().len(), 6);
            say(stream, "805705769", "You don't have permission.");
        }]);
        assert_eq!(
            add(port, &["ws/sub"]).unwrap(),
            "1 file opened for add, 2 files already in the depot or open, \
             1 file left out by the ignore rules, \
             1 file left out: hidden, a link or an unusual name"
        );
        // The workspace folder itself.
        let error = add(port, &["ws"]).unwrap_err();
        assert!(
            error.starts_with("You don't have permission. · 2 files left out by"),
            "{error}"
        );
        server.join().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let deep = base.join("ws/sub/deep");
            let mode = |mode| {
                std::fs::set_permissions(&deep, std::fs::Permissions::from_mode(mode)).unwrap()
            };
            mode(0);
            // Root reads it all the same.
            if std::fs::read_dir(&deep).is_err() {
                let error = add(1, &["ws/sub"]).unwrap_err();
                assert!(error.contains("Nothing added"), "{error}");
            }
            mode(0o755);
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_sync_says_what_it_did_and_what_it_kept() {
        let cancel = CancelToken::new();
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-sync-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("mine"), "work").unwrap();
        let root = base.to_str().unwrap();
        let sync = |port, path: &str| {
            let seen = AtomicUsize::new(0);
            let said = act(
                &config(port),
                root,
                Action::Sync,
                path,
                &seen,
                &cancel,
                None,
            );
            (said, seen.into_inner())
        };
        for bad in ["//depot/.../a", "//depot/*", "//depot/a#1", "...", "-f"] {
            assert!(sync(1, bad).0.unwrap_err().contains("safely"), "{bad}");
        }

        let (port, server) = serve(vec![|command, stream| {
            assert_eq!(command.func(), Some("user-sync"));
            assert_eq!(command.args(), [&b"//depot/..."[..]]);
            let root = std::env::temp_dir().canonicalize().unwrap();
            let root = root.join(format!("fc-sync-{}", std::process::id()));
            for (name, did) in [("new", "added as"), ("mine", "updating")] {
                let path = root.join(name);
                say(stream, "318773594", &format!("//depot/x#2 - {did} x"));
                let open = [
                    ("path", path.to_str().unwrap()),
                    ("handle", "sync"),
                    ("haveDigest", ""),
                    ("func", "client-OpenFile"),
                ];
                send(stream, &open);
                for func in ["client-WriteFile", "client-CloseFile"] {
                    let data = if func == "client-WriteFile" {
                        "text"
                    } else {
                        ""
                    };
                    send(
                        stream,
                        &[("data", data), ("handle", "sync"), ("func", func)],
                    );
                }
            }
            say(stream, "318773589", "//depot/y#3 - deleted as y");
            say(
                stream,
                "402659753",
                "//depot/z#4 - is opened and not being changed",
            );
        }]);
        let (said, seen) = sync(port, "//depot/...");
        let said = said.unwrap_err();
        assert!(said.contains("mine has local changes"), "{said}");
        let did = " · 1 file updated, 1 file removed, 1 file open, to be resolved";
        assert!(said.ends_with(did) && seen == 2, "{said}");
        assert_eq!(std::fs::read(base.join("new")).unwrap(), b"text");
        assert_eq!(std::fs::read(base.join("mine")).unwrap(), b"work");
        server.join().unwrap();

        let (port, server) = serve(vec![|_, stream| {
            say(stream, "554768772", "File(s) up-to-date.");
        }]);
        assert_eq!(sync(port, "//depot/a").0.unwrap(), "File(s) up-to-date.");
        server.join().unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_submit_takes_only_what_the_user_saw() {
        fn empty(command: &Message, _: &mut TcpStream) {
            assert_eq!(command.func(), Some("user-changes"));
        }
        fn seven(_: &Message, stream: &mut TcpStream) {
            let fields = [
                ("change", "7"),
                ("description", "'old'"),
                ("func", "client-FstatInfo"),
            ];
            send(stream, &fields);
        }
        fn open(command: &Message, stream: &mut TcpStream) {
            assert_eq!(command.func(), Some("user-opened"));
            for (path, action) in [("//depot/a", "edit"), ("//depot/b", "add")] {
                let fields = [
                    ("depotFile", path),
                    ("action", action),
                    ("change", "change 7"),
                    ("func", "client-FstatInfo"),
                ];
                send(stream, &fields);
            }
        }
        let file = |path: &str, action: &str| (path.to_string(), action.to_string());
        let what = Submission {
            change: 7,
            description: String::new(),
            files: vec![file("//depot/b", "add"), file("//depot/a", "edit")],
        };
        let cancel = CancelToken::new();
        let go = |what: &Submission, steps: Vec<Step>| {
            let (port, server) = serve(steps);
            let seen = AtomicUsize::new(0);
            let said = submit(&config(port), "/ws", what, &seen, &cancel, None);
            server.join().unwrap();
            (said, seen.into_inner())
        };

        let (said, seen) = go(
            &what,
            vec![seven, empty, open, |command, stream| {
                assert_eq!(command.func(), Some("user-submit"));
                assert_eq!(command.args(), [&b"-c"[..], b"7"]);
                say(stream, "285219968", "Submitting change 7.");
                say(stream, "318773583", "edit //depot/a#2");
                say(stream, "318773583", "add //depot/b#1");
                say(stream, "285219968", "Change 7 submitted.");
            }],
        );
        assert_eq!((said.unwrap().as_str(), seen), ("Change 7 submitted.", 2));

        // The refusal names the file, and an unclear end is not called harmless.
        let mut told = what.clone();
        told.description = " new ".into();
        let refuse: Step = |command, stream| {
            assert_eq!(command.args(), [&b"-c"[..], b"7"]);
            say(stream, "318773565", "/ws/a - must resolve //depot/a#3");
            say(stream, "839061543", "Merges still pending.");
        };
        let form: Step = |command, stream| {
            assert_eq!(command.args(), [&b"-o"[..], b"7"]);
            let form = "Change:\t7\n\nDescription:\n\told\n\nFiles:\n\t//depot/a\n";
            send(stream, &[("data", form), ("func", "client-OutputData")]);
        };
        let save: Step = |command, stream| {
            assert_eq!(command.args(), [&b"-i"[..]]);
            let ask = [("confirm", "dm-Save"), ("func", "client-InputData")];
            send(stream, &ask);
            let form = decode(stream).unwrap().unwrap();
            let form = form.get_str("data").unwrap();
            assert!(
                form.contains("\tnew\n") && form.contains("//depot/a"),
                "{form}"
            );
            say(stream, "285219968", "Change 7 updated.");
        };
        let steps = vec![seven, empty, open, form, save, refuse];
        let error = go(&told, steps).0.unwrap_err();
        assert_eq!(error, "/ws/a - must resolve //depot/a#3. Nothing submitted");
        let hang_up: Step = |_, stream| {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        };
        let error = go(&what, vec![seven, empty, open, hang_up]).0.unwrap_err();
        assert!(error.contains("may already have submitted"), "{error}");

        // Neither of these reaches the submit.
        let mut less = what.clone();
        less.files.pop();
        let error = go(&less, vec![seven, empty, open]).0.unwrap_err();
        assert!(error.starts_with("Other files are open"), "{error}");
        let error = go(&what, vec![empty, empty, open]).0.unwrap_err();
        assert_eq!(error, "Enter a description first");
    }

    #[test]
    fn a_broken_write_is_not_reported_as_harmless() {
        let cancel = CancelToken::new();
        let (port, server) = serve(vec![|command, stream| {
            assert_eq!(command.args(), [&b"-d"[..], b"ws"]);
            say(stream, "805379477", "Client 'ws' has files open.");
        }]);
        let error = delete(&config(port), &cancel, None).unwrap_err();
        assert_eq!(error, "Client 'ws' has files open.");
        server.join().unwrap();

        let (port, server) = serve(vec![|_, stream| {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }]);
        let error = delete(&config(port), &cancel, None).unwrap_err();
        assert!(error.contains("may already have done it"), "{error}");
        server.join().unwrap();

        // Nothing listens: certainly not carried out.
        let error = delete(&config(port), &cancel, None).unwrap_err();
        assert!(!error.contains("may already"), "{error}");
    }
}

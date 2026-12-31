//! Output sink used by a client session.
//!
//! The CLI writes to stdout/stderr and prompts on the terminal; the GUI sends
//! events to its UI thread. Keeping this abstraction in the core means both
//! front ends share exactly the same protocol, transfer, and ticket logic.

/// A destination for session output and password prompts.
pub trait Ui {
    /// One informational or error line, already rendered.
    fn line(&mut self, text: &str, error: bool);

    /// Raw output bytes (file content, diffs, command output streams).
    fn text(&mut self, data: &[u8]);

    /// Raw bytes for an error record. Machine formats use this to keep stderr
    /// independently parsable instead of wrapping a record in a text line.
    fn error_text(&mut self, data: &[u8]) {
        let text = String::from_utf8_lossy(data);
        self.line(text.trim_end_matches('\n'), true);
    }

    /// A warning line. It uses stderr like an error but keeps its own message
    /// type when the CLI tags output.
    fn warning(&mut self, text: &str) {
        self.line(text, true);
    }

    /// Verbose protocol trace (stderr in the CLI).
    fn debug(&mut self, text: &str);

    /// Read a password for a server prompt.
    fn password(&mut self, prompt: &str) -> Result<String, String>;

    /// Let the user change a form. Returns the new text.
    fn edit(&mut self, _form: &str) -> Result<String, String> {
        Err("the server wants a form filled in; give the description with -d".to_string())
    }
}

/// Opens `form` in the user's editor and returns what was saved.
pub fn edit_in(editor: &str, form: &str) -> Result<String, String> {
    use std::io::Write;
    let folder = std::env::temp_dir();
    let (mut file, path) = crate::session::create_download_temp(&folder)
        .map_err(|error| format!("cannot write a form in {}: {error}", folder.display()))?;
    let written = file.write_all(form.as_bytes());
    drop(file);
    // The setting may carry arguments, so the shell takes it apart.
    let mut command = if cfg!(windows) {
        // ponytail: an editor path with spaces needs a wrapper script here.
        let mut words = editor.split_whitespace();
        let mut command = std::process::Command::new(words.next().unwrap_or("notepad"));
        command.args(words);
        command
    } else {
        let mut command = std::process::Command::new("sh");
        command.args(["-c", &format!("{editor} \"$1\""), "sh"]);
        command
    };
    let text = written
        .and_then(|()| command.arg(&path).status())
        .map_err(|error| format!("cannot start the editor '{editor}': {error}"))
        .and_then(|status| match status.success() {
            true => std::fs::read_to_string(&path).map_err(|error| format!("read form: {error}")),
            false => Err(format!("the editor '{editor}' ended with {status}")),
        });
    let _ = std::fs::remove_file(&path);
    text
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn an_editor_with_arguments_changes_the_form() {
        let edit = |editor| super::edit_in(editor, "a <b>\n");
        assert_eq!(edit("sed -i s/b/c/"), Ok("a <c>\n".to_string()));
        assert_eq!(edit("true"), Ok("a <b>\n".to_string()));
        assert!(edit("false").is_err());
    }
}

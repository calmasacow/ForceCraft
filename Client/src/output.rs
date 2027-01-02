//! Output rendering for the client core.
//!
//! Two shapes live here. The `Record`/`render` path keeps the self-described
//! wrappers used by local utilities, local diagnostics and the desktop query
//! stream (`OutputOptions::legacy`). The `reference_*` helpers own the
//! server-boundary shapes: tagged `... ` field lines, sorted-key JSON records,
//! line-delimited JSON data/info/message records and the small Python `marshal`
//! subset. `Session`, `write_outcome` and the close-diff path delegate to these
//! helpers so field ordering and escaping are decided in one place.
//!
//! Field values are strings, including numeric fields, because the wire records
//! carry their text form. This keeps a value such as `#3` or `change 12`
//! unchanged while still giving consumers stable names.

use serde_json::{Map, Value};
use std::fmt::Write as _;
use std::io::{self, Write};

/// Selected representation for command output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    /// Original line-oriented text. The default and byte-stable path.
    #[default]
    Human,
    /// One JSON object per line (`-Mj`).
    Json,
    /// `field value` lines and a blank separator (`-z`).
    Tagged,
    /// Python-compatible `marshal` dictionaries (`-G`).
    Marshalled,
}

/// Global output controls that do not change command execution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OutputOptions {
    pub format: Format,
    /// Prefix each human output line with its message type (`-s`).
    pub message_tags: bool,
    /// Write transfer progress to stderr (`-I`).
    pub progress: bool,
    /// Keep the older self-described record wrappers used by the desktop
    /// query stream and the local utility fixtures. The command line leaves
    /// this off so server replies keep the browser/script shapes.
    pub legacy: bool,
    /// Request tagged server fields (`-ztag`). `-G` turns this on as well;
    /// `-Mg` asks only for form definitions (`specstring`) without fields.
    pub tag: bool,
}

impl OutputOptions {
    pub fn is_machine(self) -> bool {
        self.format != Format::Human
    }

    /// Protocol variables to include in the opening handshake: whether named
    /// server fields are requested, and whether form definitions are wanted.
    pub fn greeting_fields(self) -> (bool, bool) {
        if self.legacy {
            return (false, false);
        }
        let tag = self.tag || matches!(self.format, Format::Tagged);
        let spec = matches!(self.format, Format::Json | Format::Marshalled);
        (tag, spec)
    }
}

/// One output unit. Field order is preserved for tagged and marshalled output;
/// JSON sorts the keys for a stable representation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    fields: Vec<(String, String)>,
}

impl Record {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn field(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.fields.push((name.into(), value.into()));
        self
    }

    pub fn push(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.fields.push((name.into(), value.into()));
    }

    /// Test-only accessor: production callers render records through [`render`]
    /// or [`write_record`] instead of inspecting the field list.
    #[cfg(test)]
    pub fn fields(&self) -> &[(String, String)] {
        &self.fields
    }

    /// A record for one raw output frame. Valid UTF-8 stays readable; other
    /// bytes are base64 so the record remains valid text in every format.
    pub fn data(data: &[u8]) -> Self {
        match std::str::from_utf8(data) {
            Ok(text) => Self::new()
                .field("recordType", "data")
                .field("encoding", "utf8")
                .field("data", text),
            Err(_) => Self::new()
                .field("recordType", "data")
                .field("encoding", "base64")
                .field("data", base64(data)),
        }
    }

    pub fn spec(spec: &str) -> Self {
        Self::new()
            .field("recordType", "spec")
            .field("spec", spec)
    }

    pub fn error(message: &str) -> Self {
        Self::new()
            .field("recordType", "error")
            .field("severity", "error")
            .field("error", message)
    }

    pub fn warning(message: &str) -> Self {
        Self::new()
            .field("recordType", "warning")
            .field("severity", "warning")
            .field("warning", message)
    }
}

/// Render one record, including its trailing newline (and, for tagged output,
/// the blank line that separates records).
pub fn render(format: Format, record: &Record) -> Vec<u8> {
    match format {
        Format::Json => render_json(record).into_bytes(),
        Format::Tagged => render_tagged(record).into_bytes(),
        Format::Marshalled => render_marshalled(record),
        Format::Human => Vec::new(),
    }
}

fn render_json(record: &Record) -> String {
    let mut object = Map::new();
    for (name, value) in &record.fields {
        object.insert(name.clone(), Value::String(value.clone()));
    }
    let mut line = serde_json::to_string(&Value::Object(object))
        .expect("serializing string fields cannot fail");
    line.push('\n');
    line
}

fn render_tagged(record: &Record) -> String {
    let mut out = String::new();
    for (name, value) in &record.fields {
        let _ = writeln!(out, "{name} {}", escape_tag(value));
    }
    out.push('\n');
    out
}

/// Make one line-oriented value safe for a terminal. Newline and tab keep their
/// layout role; every other Unicode control character is written as a visible
/// escape so an ESC/OSC sequence in server text cannot reach the terminal.
pub fn sanitize_terminal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch == '\n' || ch == '\t' {
            out.push(ch);
        } else if ch.is_control() {
            let value = ch as u32;
            if value <= 0xff {
                let _ = write!(out, "\\x{value:02x}");
            } else {
                let _ = write!(out, "\\u{{{value:04x}}}");
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn escape_tag(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            other if other.is_control() => {
                let value = other as u32;
                if value <= 0xff {
                    let _ = write!(out, "\\x{value:02x}");
                } else {
                    let _ = write!(out, "\\u{{{value:04x}}}");
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Marshal version 2 dictionaries with string values. Python's
/// `marshal.load` reads this subset; each record is self-delimiting, so a
/// stream of records can be read with repeated loads until EOF.
fn render_marshalled(record: &Record) -> Vec<u8> {
    let mut out = Vec::new();
    out.push(b'{');
    for (name, value) in &record.fields {
        marshal_string(&mut out, name);
        marshal_string(&mut out, value);
    }
    out.push(b'0');
    out
}

fn marshal_string(out: &mut Vec<u8>, value: &str) {
    out.push(b'u');
    out.extend_from_slice(&(value.len() as u32).to_le_bytes());
    out.extend_from_slice(value.as_bytes());
}

/// Standard base64 with padding, used only for non-UTF-8 payload records.
pub fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[((triple >> 18) & 0x3f) as usize] as char);
        out.push(ALPHABET[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Write one rendered record to a sink. Callers choose stdout for data and
/// stderr for error records, so the two streams stay independently parsable.
pub fn write_record(out: &mut impl Write, format: Format, record: &Record) -> io::Result<()> {
    out.write_all(&render(format, record))
}

/// Protocol markers and metadata that are bookkeeping, not display fields.
pub fn field_visible(name: &str) -> bool {
    !name.is_empty() && !matches!(name, "func" | "specFormatted" | "specdef")
}

/// Tagged field lines as the reference client writes them: a three-dot prefix,
/// a second level for names starting with `other`, one space before the raw
/// value, and a blank line after the record.
pub fn reference_tagged_fields(fields: &[(String, String)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, value) in fields {
        if !field_visible(name) {
            continue;
        }
        let prefix = if name.starts_with("other") {
            "... ... "
        } else {
            "... "
        };
        out.extend_from_slice(prefix.as_bytes());
        out.extend_from_slice(name.as_bytes());
        out.push(b' ');
        out.extend_from_slice(value.as_bytes());
        out.push(b'\n');
    }
    out.push(b'\n');
    out
}

/// One JSON object per field record, keys sorted, every value a string.
pub fn reference_json_fields(fields: &[(String, String)]) -> Vec<u8> {
    let mut object = Map::new();
    for (name, value) in fields {
        if field_visible(name) {
            object.insert(name.clone(), Value::String(value.clone()));
        }
    }
    let mut line = serde_json::to_string(&Value::Object(object))
        .expect("serializing string fields cannot fail");
    line.push('\n');
    line.into_bytes()
}

/// Compute the generic and severity parts encoded in numeric message ids. A
/// multi-message record keeps the highest severity and the generic of the last
/// entry that reaches it.
pub fn reference_message_kinds(codes: &[&str]) -> (u32, u32, &'static str) {
    let parsed: Vec<u32> = codes.iter().filter_map(|code| code.parse().ok()).collect();
    let severity = parsed
        .iter()
        .map(|code| (code >> 28) & 0x0f)
        .max()
        .unwrap_or(2);
    let generic = parsed
        .iter()
        .rev()
        .find(|code| ((*code >> 28) & 0x0f) == severity)
        .or_else(|| parsed.last())
        .map_or(17, |code| (code >> 16) & 0xff);
    let format = match severity {
        0 | 1 => "info",
        2 => "warning",
        _ => "error",
    };
    (generic, severity, format)
}

/// One JSON object for a warning or error reply. The numeric message ids keep
/// their number types; `data` is the already formatted text.
pub fn reference_json_message(
    entries: &[(u32, u32, String)],
    data: &str,
    generic: u32,
    severity: u32,
    severity_format: &str,
) -> Vec<u8> {
    let mut object = Map::new();
    object.insert("data".to_string(), Value::String(data.to_string()));
    object.insert("generic".to_string(), Value::Number(generic.into()));
    object.insert("severity".to_string(), Value::Number(severity.into()));
    object.insert(
        "severityformat".to_string(),
        Value::String(severity_format.to_string()),
    );
    for (index, code, fmt) in entries {
        object.insert(format!("code{index}"), Value::Number((*code).into()));
        object.insert(format!("fmt{index}"), Value::String(fmt.clone()));
    }
    let mut line = serde_json::to_string(&Value::Object(object))
        .expect("serializing message fields cannot fail");
    line.push('\n');
    line.into_bytes()
}

/// A plain text record in line-delimited JSON form.
pub fn reference_json_data(data: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(data);
    let mut object = Map::new();
    object.insert("data".to_string(), Value::String(text.into_owned()));
    let mut line = serde_json::to_string(&Value::Object(object))
        .expect("serializing data text cannot fail");
    line.push('\n');
    line.into_bytes()
}

/// A formatted informational line in JSON form: data plus a numeric level.
pub fn reference_json_info(text: &str, level: u32) -> Vec<u8> {
    let mut object = Map::new();
    object.insert("data".to_string(), Value::String(text.to_string()));
    object.insert("level".to_string(), Value::Number(level.into()));
    let mut line = serde_json::to_string(&Value::Object(object))
        .expect("serializing info text cannot fail");
    line.push('\n');
    line.into_bytes()
}

/// Marshal version 2 string with the short type mark the reference client uses.
fn marshal_ref_string(out: &mut Vec<u8>, value: &[u8]) {
    out.push(b's');
    out.extend_from_slice(&(value.len() as i32).to_le_bytes());
    out.extend_from_slice(value);
}

fn marshal_ref_int(out: &mut Vec<u8>, value: u32) {
    out.push(b'i');
    out.extend_from_slice(&(value as i32).to_le_bytes());
}

fn marshal_ref_pair(out: &mut Vec<u8>, name: &str, value: &[u8]) {
    marshal_ref_string(out, name.as_bytes());
    marshal_ref_string(out, value);
}

/// One marshal dictionary for a field record: `code` is `stat`, followed by
/// the display fields in the order the server sent them.
pub fn reference_marshal_fields(fields: &[(String, String)]) -> Vec<u8> {
    let mut out = vec![b'{'];
    marshal_ref_pair(&mut out, "code", b"stat");
    for (name, value) in fields {
        if field_visible(name) {
            marshal_ref_pair(&mut out, name, value.as_bytes());
        }
    }
    out.push(b'0');
    out
}

/// One marshal dictionary for raw output bytes: `code` is `text`.
pub fn reference_marshal_text(data: &[u8]) -> Vec<u8> {
    let mut out = vec![b'{'];
    marshal_ref_pair(&mut out, "code", b"text");
    marshal_ref_pair(&mut out, "data", data);
    out.push(b'0');
    out
}

/// One marshal dictionary for an informational line: `code` is `info`.
pub fn reference_marshal_info(text: &str, level: u32) -> Vec<u8> {
    let mut out = vec![b'{'];
    marshal_ref_pair(&mut out, "code", b"info");
    marshal_ref_string(&mut out, b"level");
    marshal_ref_int(&mut out, level);
    marshal_ref_pair(&mut out, "data", text.as_bytes());
    out.push(b'0');
    out
}

/// One marshal dictionary for a warning or error reply.
pub fn reference_marshal_message(
    entries: &[(u32, u32, String)],
    data: &str,
    generic: u32,
    severity: u32,
    severity_format: &str,
) -> Vec<u8> {
    let mut out = vec![b'{'];
    marshal_ref_pair(&mut out, "code", b"error");
    marshal_ref_pair(&mut out, "data", data.as_bytes());
    marshal_ref_string(&mut out, b"severity");
    marshal_ref_int(&mut out, severity);
    marshal_ref_string(&mut out, b"generic");
    marshal_ref_int(&mut out, generic);
    marshal_ref_pair(&mut out, "severityformat", severity_format.as_bytes());
    for (index, code, fmt) in entries {
        marshal_ref_string(&mut out, format!("code{index}").as_bytes());
        marshal_ref_int(&mut out, *code);
        marshal_ref_string(&mut out, format!("fmt{index}").as_bytes());
        marshal_ref_string(&mut out, fmt.as_bytes());
    }
    out.push(b'0');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_records_are_one_valid_object_per_line() {
        let record = Record::new()
            .field("recordType", "data")
            .field("data", "first\nsecond")
            .field("path", "//depot/a.txt");
        let rendered = String::from_utf8(render(Format::Json, &record)).unwrap();
        assert_eq!(rendered.lines().count(), 1);
        let parsed: Value = serde_json::from_str(rendered.trim_end()).unwrap();
        assert_eq!(parsed["data"], "first\nsecond");
        assert_eq!(parsed["path"], "//depot/a.txt");
    }

    #[test]
    fn tagged_records_use_field_value_lines_and_a_blank_separator() {
        let record = Record::new()
            .field("depotFile", "//depot/a.txt")
            .field("description", "two\nlines");
        assert_eq!(
            String::from_utf8(render(Format::Tagged, &record)).unwrap(),
            "depotFile //depot/a.txt\ndescription two\\nlines\n\n"
        );
    }

    #[test]
    fn terminal_text_does_not_relay_escape_sequences() {
        let text = "safe\x1b]0;owned\x07\ttab\nnext\r";
        assert_eq!(
            sanitize_terminal(text),
            "safe\\x1b]0;owned\\x07\ttab\nnext\\x0d"
        );
        let record = Record::new().field("log", "line\x1b[2J");
        assert_eq!(
            String::from_utf8(render(Format::Tagged, &record)).unwrap(),
            "log line\\x1b[2J\n\n"
        );
        // JSON already escapes control characters and keeps one record per line.
        let rendered = String::from_utf8(render(Format::Json, &record)).unwrap();
        assert!(rendered.contains("\\u001b"), "{rendered}");
    }

    #[test]
    fn marshalled_records_match_pythons_version_two_layout() {
        let record = Record::new()
            .field("depotFile", "//depot/a.txt")
            .field("rev", "#1");
        assert_eq!(
            render(Format::Marshalled, &record),
            b"{\x75\x09\x00\x00\x00depotFile\x75\x0d\x00\x00\x00//depot/a.txt\x75\x03\x00\x00\x00rev\x75\x02\x00\x00\x00#10".to_vec()
        );
    }

    #[test]
    fn binary_data_is_base64_in_text_records() {
        let record = Record::data(&[0xff, 0x00, 0x01]);
        assert_eq!(record.fields()[1].1, "base64");
        assert_eq!(record.fields()[2].1, "/wAB");
    }

    #[test]
    fn base64_pads_the_final_group() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
    }

    #[test]
    fn reference_tagged_fields_keep_raw_values_and_mark_nested_records() {
        let fields = vec![
            ("depotFile".to_string(), "//depot/a.txt".to_string()),
            ("func".to_string(), "client-FstatInfo".to_string()),
            ("specFormatted".to_string(), String::new()),
            ("specdef".to_string(), "ignored".to_string()),
            ("isMapped".to_string(), String::new()),
            ("otherOpen".to_string(), "1".to_string()),
            ("data".to_string(), "line\nnext".to_string()),
        ];
        assert_eq!(
            String::from_utf8(reference_tagged_fields(&fields)).unwrap(),
            "... depotFile //depot/a.txt\n... isMapped \n... ... otherOpen 1\n\
             ... data line\nnext\n\n"
        );
    }

    #[test]
    fn reference_json_fields_sort_keys_and_omit_markers() {
        let fields = vec![
            ("depotFile".to_string(), "//depot/a.txt".to_string()),
            ("func".to_string(), "client-FstatInfo".to_string()),
            ("otherOpen".to_string(), "1".to_string()),
            ("rev".to_string(), "1".to_string()),
        ];
        assert_eq!(
            String::from_utf8(reference_json_fields(&fields)).unwrap(),
            "{\"depotFile\":\"//depot/a.txt\",\"otherOpen\":\"1\",\"rev\":\"1\"}\n"
        );
    }

    #[test]
    fn reference_message_shapes_use_derived_severity_and_numeric_codes() {
        let entries = vec![(0, 822220069, "%path% - no such file(s).".to_string())];
        let (generic, severity, format) = reference_message_kinds(&["822220069"]);
        assert_eq!((generic, severity, format), (2, 3, "error"));
        let json = String::from_utf8(reference_json_message(
            &entries,
            "//depot/missing - no such file(s).\n",
            generic,
            severity,
            format,
        ))
        .unwrap();
        assert_eq!(
            json,
            "{\"code0\":822220069,\"data\":\"//depot/missing - no such file(s).\\n\",\
             \"fmt0\":\"%path% - no such file(s).\",\"generic\":2,\"severity\":3,\
             \"severityformat\":\"error\"}\n"
        );
    }

    #[test]
    fn reference_marshal_records_use_short_string_and_integer_marks() {
        let fields = vec![
            ("depotFile".to_string(), "//depot/a.txt".to_string()),
            ("rev".to_string(), "1".to_string()),
        ];
        let mut expected = b"{s\x04\0\0\0codes\x04\0\0\0stat".to_vec();
        expected.extend_from_slice(b"s\x09\0\0\0depotFile");
        expected.extend_from_slice(b"s\x0d\0\0\0//depot/a.txt");
        expected.extend_from_slice(b"s\x03\0\0\0rev");
        expected.extend_from_slice(b"s\x01\0\0\0");
        expected.push(b'1');
        expected.push(b'0');
        assert_eq!(reference_marshal_fields(&fields), expected);
        let info = reference_marshal_info("done", 2);
        assert!(info.windows(7).any(|window| window == b"leveli\x02"));
        assert!(info.starts_with(b"{s\x04\0\0\0codes\x04\0\0\0info"));
        assert_eq!(
            String::from_utf8(reference_json_info("done", 2)).unwrap(),
            "{\"data\":\"done\",\"level\":2}\n"
        );
    }

    #[test]
    fn reference_message_kinds_use_highest_severity_and_last_generic() {
        assert_eq!(
            reference_message_kinds(&["822150148", "807542790"]),
            (34, 3, "error")
        );
        assert_eq!(
            reference_message_kinds(&["807542790", "822150148"]),
            (1, 3, "error")
        );
        assert_eq!(
            reference_message_kinds(&["805306368", "554768759"]),
            (0, 3, "error")
        );
    }
}

//! `grep`: searches the text of files, line by line.
//!
//! The pattern language is small and works on bytes: `. ^ $ [] () | * + ?`, `\<`
//! and `\>` for the ends of a word, and `\` before any other character stands
//! for that character. It is checked here and handed to the regex crate, whose
//! running time grows only with the length of the line.

use super::pick::{refuse, Pick};
use super::*;
use regex::bytes::{Regex, RegexBuilder};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Cursor};

/// A line this long ends the search in its file.
const LONGEST: usize = 4096;
const MOST_CONTEXT: usize = 1000;
const MOST_GROUPS: usize = 9;
const USAGE: (&str, &str) = (
    "805379499",
    "Usage: %'grep [ -a -i -n -A after -B before -C context -t -s ] [ -v | -l | -L ] [ -F | -G ] -e pattern files ...'%",
);

struct Pattern<'p> {
    text: &'p [u8],
    at: usize,
    groups: usize,
    out: String,
}

impl Pattern<'_> {
    fn next(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn take(&mut self) -> Option<u8> {
        let next = self.next();
        self.at += usize::from(next.is_some());
        next
    }

    /// Alternatives up to the end or a `)`. Tells whether a match always takes
    /// at least one character.
    fn choice(&mut self) -> Result<bool, &'static str> {
        let mut wide = true;
        loop {
            let mut any = false;
            while !matches!(self.next(), None | Some(b'|' | b')')) {
                any |= self.piece()?;
            }
            wide &= any;
            if self.next() != Some(b'|') {
                return Ok(wide);
            }
            self.at += 1;
            self.out.push('|');
        }
    }

    fn piece(&mut self) -> Result<bool, &'static str> {
        self.out.push_str("(?:");
        let wide = self.atom()?;
        self.out.push(')');
        let Some(times @ (b'*' | b'+' | b'?')) = self.next() else { return Ok(wide) };
        self.at += 1;
        if !wide && times != b'?' {
            return Err("*+ operand could be empty");
        }
        if matches!(self.next(), Some(b'*' | b'+' | b'?')) {
            return Err("nested *?+");
        }
        self.out.push(times as char);
        Ok(times == b'+')
    }

    fn atom(&mut self) -> Result<bool, &'static str> {
        let end = match self.take().unwrap_or_default() {
            b'^' => r"\A",
            b'$' => r"\z",
            b'.' => {
                self.out.push('.');
                return Ok(true);
            }
            b'[' => return self.set(),
            b'(' => {
                self.groups += 1;
                if self.groups > MOST_GROUPS {
                    return Err("too many ()");
                }
                let wide = self.choice()?;
                return if self.take() == Some(b')') { Ok(wide) } else { Err("unmatched ()") };
            }
            b'*' | b'+' | b'?' => return Err("?+* follows nothing"),
            b'\\' => match self.take() {
                None => return Err("trailing \\"),
                Some(b'<') => r"\b{start}",
                Some(b'>') => r"\b{end-half}",
                Some(byte) => {
                    self.byte(byte);
                    return Ok(true);
                }
            },
            byte => {
                self.byte(byte);
                return Ok(true);
            }
        };
        self.out.push_str(end);
        Ok(false)
    }

    fn byte(&mut self, byte: u8) {
        self.out.push_str(&format!(r"\x{byte:02X}"));
    }

    /// The rest of a `[...]`. A `]` or `-` that comes first is a character.
    fn set(&mut self) -> Result<bool, &'static str> {
        self.out.push('[');
        if self.next() == Some(b'^') {
            self.at += 1;
            self.out.push('^');
        }
        let mut last = None;
        loop {
            let Some(byte) = self.take() else { return Err("unmatched []") };
            match (byte, last) {
                (b']', Some(_)) => break,
                (b'-', Some(from)) if !matches!(self.next(), None | Some(b']')) => {
                    let to = self.take().unwrap_or_default();
                    if from > to {
                        return Err("invalid [] range");
                    }
                    self.out.push_str(&format!(r"\x{from:02X}-\x{to:02X}"));
                    last = Some(to);
                }
                _ => {
                    self.byte(byte);
                    last = Some(byte);
                }
            }
        }
        self.out.push(']');
        Ok(true)
    }
}

/// With `fold`, the lines to search have to be in upper case too.
fn compile(text: &str, fixed: bool, fold: bool) -> Result<Regex, String> {
    let text = if fold { text.to_ascii_uppercase() } else { text.to_string() };
    let mut pattern = Pattern { text: text.as_bytes(), at: 0, groups: 0, out: String::new() };
    if fixed {
        text.bytes().for_each(|byte| pattern.byte(byte));
    } else {
        pattern.choice()?;
        if pattern.next().is_some() {
            return Err("unmatched ()".into());
        }
    }
    let regex = RegexBuilder::new(&pattern.out).unicode(false).dot_matches_new_line(true).build();
    regex.map_err(|error| error.to_string())
}

#[derive(Default)]
struct Asked {
    every: bool,
    fold: bool,
    numbers: bool,
    binary: bool,
    quiet: bool,
    invert: bool,
    /// Only the files with a match, `-l`, or those without, `-L`.
    names: Option<bool>,
    after: usize,
    before: usize,
    files: Vec<String>,
}

type Wrong = (&'static str, &'static str, Vec<(&'static str, String)>, bool);

/// Reads the options. What is wrong comes back as a message and whether the
/// usage belongs to it.
fn asked(args: &[String]) -> Result<(Asked, Regex), Wrong> {
    let mut asked = Asked::default();
    let mut pattern = None;
    let (mut around, mut after, mut before) = (None, None, None);
    let (mut with, mut without, mut fixed, mut plain) = (false, false, false, false);
    let mut rest = args.iter();
    let mut args = args;
    while let Some(options) = rest.next().and_then(|arg| arg.strip_prefix('-')).filter(|text| !text.is_empty()) {
        for (at, option) in options.char_indices() {
            match option {
                'a' => asked.every = true,
                'i' => asked.fold = true,
                'n' => asked.numbers = true,
                't' => asked.binary = true,
                's' => asked.quiet = true,
                'v' => asked.invert = true,
                'l' => with = true,
                'L' => without = true,
                'F' => fixed = true,
                'G' => plain = true,
                'e' | 'A' | 'B' | 'C' => {
                    let own = &options[at + 1..];
                    let value = if own.is_empty() { rest.next().map(String::as_str) } else { Some(own) };
                    let named = vec![("option", option.to_string())];
                    let Some(value) = value else {
                        return Err(("822150149", "Option: -%option% needs argument.", named, true));
                    };
                    if option == 'e' {
                        pattern.get_or_insert(value.to_string());
                        break;
                    }
                    let Ok(count) = value.parse::<usize>() else {
                        let text = "Option: -%option% needs a non-negative integer argument.";
                        return Err(("822150177", text, named, true));
                    };
                    match option {
                        'A' => after = Some(count),
                        'B' => before = Some(count),
                        _ => around = Some(count),
                    }
                    break;
                }
                _ => {
                    let named = vec![("option", option.to_string())];
                    return Err(("822150148", "Invalid option: -%option%.", named, true));
                }
            }
        }
        args = rest.as_slice();
    }
    asked.files = args.to_vec();
    // Our own clients may leave out the `-e`.
    if pattern.is_none() && !FOREIGN.get() && !asked.files.is_empty() {
        pattern = Some(asked.files.remove(0));
    }
    let usage = (USAGE.0, USAGE.1, Vec::new(), false);
    if asked.files.is_empty() {
        return Err(("805372935", "Missing/wrong number of arguments.", Vec::new(), true));
    }
    let Some(pattern) = pattern else { return Err(usage) };
    if [asked.invert, with, without].iter().filter(|set| **set).count() > 1 || (fixed && plain) {
        return Err(usage);
    }
    asked.names = (with || without).then_some(with);
    asked.after = after.or(around).unwrap_or(0);
    asked.before = before.or(around).unwrap_or(0);
    let most = asked.after.max(asked.before);
    if most > MOST_CONTEXT {
        let values = vec![("context", most.to_string()), ("maxcontext", MOST_CONTEXT.to_string())];
        return Err(("838867378", "%context%: larger than maximum of %maxcontext%", values, false));
    }
    if asked.files.iter().any(String::is_empty) {
        return Err(("805378144", "An empty string is not allowed as a file name.", Vec::new(), false));
    }
    let regex = compile(&pattern, fixed, asked.fold)
        .map_err(|text| ("822150174", "Regular expression error: %text%", vec![("text", text)], false))?;
    Ok((asked, regex))
}

pub(super) fn open(root: &str, revision: &Revision, kind: &str) -> std::io::Result<Box<dyn BufRead>> {
    let mut body: Box<dyn BufRead> = if !revision.content.is_empty() || revision.content_id.is_empty() {
        Box::new(Cursor::new(revision.content.clone()))
    } else {
        Box::new(BufReader::new(BodyReader::open(root, &revision.content_id)?))
    };
    let mark = body.fill_buf()?.get(..2).map(|start| [start[0], start[1]]);
    let little = mark == Some([0xFF, 0xFE]);
    if !kind.starts_with("utf16") || !(little || mark == Some([0xFE, 0xFF])) {
        return Ok(body);
    }
    if revision.content_size > max_text_materialize() {
        return Err(std::io::Error::other("the file is too large to convert"));
    }
    let mut bytes = Vec::new();
    body.read_to_end(&mut bytes)?;
    let unit = |pair: &[u8]| {
        let pair = [pair[0], pair[1]];
        if little { u16::from_le_bytes(pair) } else { u16::from_be_bytes(pair) }
    };
    let units: Vec<u16> = bytes[2..].chunks_exact(2).map(unit).collect();
    Ok(Box::new(Cursor::new(String::from_utf16_lossy(&units).into_bytes())))
}

struct Search<'s, W: Write> {
    stream: &'s mut W,
    root: &'s str,
    asked: &'s Asked,
    regex: &'s Regex,
    /// Something was shown, so the next group of lines needs a mark before it.
    shown: bool,
}

impl<W: Write> Search<'_, W> {
    fn show(&mut self, depot: &str, rev: &str, number: usize, line: &[u8], kind: &str) -> std::io::Result<()> {
        let mark = if kind == "match" { ":" } else { "-" };
        let mut m = Message::new();
        if tagged::on() {
            if self.asked.after + self.asked.before > 0 {
                m.put("+type", kind);
            }
            // ponytail: only the first place in the line is told.
            let line = if self.asked.fold { line.to_ascii_uppercase() } else { line.to_vec() };
            if let Some(place) = self.regex.find(&line).filter(|_| kind == "match" && !self.asked.invert) {
                m.put("+matchBegin0", place.start().to_string()).put("+matchEnd0", place.end().to_string());
            }
        }
        if self.asked.numbers {
            m.put("code0", "369105429")
                .put("fmt0", "%depotFile%%depotRev%%separator1%%linenumber%%separator2%%linecontent%")
                .put("depotFile", depot)
                .put("depotRev", rev)
                .put("separator1", mark)
                .put("linenumber", number.to_string())
                .put("separator2", mark);
        } else {
            m.put("code0", "335550995")
                .put("fmt0", "%depotFile%%depotRev%%separator%%linecontent%")
                .put("depotFile", depot)
                .put("depotRev", rev)
                .put("separator", mark);
        }
        m.put("linecontent", line).put("func", "client-Message");
        self.shown = true;
        send(self.stream, &m)
    }

    fn file(&mut self, depot: &str, kind: &str, revision: &Revision) -> std::io::Result<()> {
        let rev = format!("#{}", revision.rev);
        let mut body = match open(self.root, revision, kind) {
            Ok(body) => body,
            Err(error) => return self.unreadable(depot, &rev, &error),
        };
        let context = self.asked.after + self.asked.before > 0;
        let mut waiting: VecDeque<(usize, Vec<u8>)> = VecDeque::new();
        let (mut left, mut last) = (0, None);
        let mut found = false;
        for number in 1.. {
            let mut line = Vec::new();
            if let Err(error) = (&mut body).take(LONGEST as u64).read_until(b'\n', &mut line) {
                return self.unreadable(depot, &rev, &error);
            }
            if line.is_empty() {
                break;
            }
            if line.last() == Some(&b'\n') {
                line.pop();
            } else if line.len() == LONGEST {
                if self.asked.quiet {
                    return Ok(());
                }
                let values = [
                    ("depotFile", depot),
                    ("depotRev", &rev),
                    ("linenumber", &number.to_string()),
                    ("maxlinelength", &LONGEST.to_string()),
                ];
                let text = "%depotFile%%depotRev% - line %linenumber%: maximum line length of %maxlinelength% exceeded";
                return send_message_line(self.stream, "603986454", text, &values);
            }
            let hit = match self.asked.fold {
                true => self.regex.is_match(&line.to_ascii_uppercase()),
                false => self.regex.is_match(&line),
            } != self.asked.invert;
            found |= hit;
            if self.asked.names.is_some() {
                if hit {
                    break;
                }
                continue;
            }
            if hit {
                let first = waiting.front().map_or(number, |(first, _)| *first);
                if context && self.shown && last != Some(first - 1) {
                    send_message_line(self.stream, "268442136", "--", &[])?;
                }
                for (number, line) in waiting.drain(..) {
                    self.show(depot, &rev, number, &line, "before")?;
                }
                left = self.asked.after;
            } else if left > 0 {
                left -= 1;
            } else {
                if self.asked.before > 0 {
                    if waiting.len() == self.asked.before {
                        waiting.pop_front();
                    }
                    waiting.push_back((number, line));
                }
                continue;
            }
            self.show(depot, &rev, number, &line, if hit { "match" } else { "after" })?;
            last = Some(number);
        }
        if self.asked.names == Some(found) {
            let values = [("depotFile", depot), ("depotRev", rev.as_str())];
            send_message_line(self.stream, "301996564", "%depotFile%%depotRev%", &values)?;
        }
        Ok(())
    }

    fn unreadable(&mut self, depot: &str, rev: &str, error: &std::io::Error) -> std::io::Result<()> {
        eprintln!("forcecraft: cannot search {depot}{rev}: {error}");
        let values = [("depotFile", depot), ("depotRev", rev)];
        send_message_line(self.stream, "822220069", "%depotFile%%depotRev% - cannot be read on the server.", &values)
    }
}

/// Answers `grep`.
pub(super) fn answer(
    stream: &mut impl Write,
    state: &Arc<RwLock<State>>,
    root: &str,
    (client, user, cwd): (&str, &str, &str),
    msg: &Message,
) -> std::io::Result<()> {
    let args: Vec<String> = msg.args().iter().map(|arg| String::from_utf8_lossy(arg).into_owned()).collect();
    let (asked, regex) = match asked(&args) {
        Ok(asked) => asked,
        Err((code, text, values, usage)) => {
            let mut m = Message::new();
            m.put("code0", code).put("fmt0", text);
            if usage {
                m.put("code1", USAGE.0).put("fmt1", USAGE.1);
            }
            for (name, value) in values {
                m.put(name, value);
            }
            m.put("func", "client-Message");
            send(stream, &m)?;
            return send_release(stream);
        }
    };
    let mut search = Search { stream, root, asked: &asked, regex: &regex, shown: false };
    let searched = |kind: &str| asked.binary || !["binary", "apple", "resource"].iter().any(|raw| kind.starts_with(raw));
    for typed in &asked.files {
        // Newest revisions come from the store one at a time, without loading
        // the whole list of files.
        let plain = !asked.every && !typed.contains(['#', '@']);
        if !plain || !metadata_store_reads() {
            ensure_snapshot_files(state, root);
        }
        let parsed = Pick::parse(&state.read_ok(), client, cwd, typed);
        let mut pick = match parsed {
            Ok(pick) => pick,
            Err(refusal) => {
                refuse(search.stream, &refusal)?;
                continue;
            }
        };
        pick.anywhere = !FOREIGN.get() && !typed.contains('/');
        let exact = !is_pattern(&pick.pattern) && !pick.anywhere;
        // Whether there was a file at all, one that may be read, and one to search.
        let (mut known, mut readable, mut text) = (false, false, false);
        let mut one = |search: &mut Search<_>, depot: &str, kind: &str, revisions: &[Revision]| {
            for revision in revisions.iter().filter(|revision| !deletes_file(&revision.action)) {
                known = true;
                if !has_read_access(&state.read_ok(), user, depot) {
                    return Ok(());
                }
                readable = true;
                if searched(kind) {
                    text = true;
                    search.file(depot, kind, revision)?;
                }
            }
            Ok(())
        };
        let from_store = (plain && metadata_store_reads()).then(|| {
            let named = [if pick.anywhere { typed.clone() } else { pick.pattern.clone() }];
            for_each_store_record(root, &named, false, |depot| pick.matches(depot), |depot, file| {
                one(&mut search, &depot, &file.head_type, &[file.head_revision()])
            })
        });
        if let Some(result) = from_store.flatten() {
            result?;
        } else {
            ensure_snapshot_files(state, root);
            pick.load(state, root, asked.every);
            let depots: Vec<String> = pick.files(&state.read_ok()).into_iter().map(|(depot, _)| depot.clone()).collect();
            for depot in depots {
                let (kind, revisions) = {
                    let st = state.read_ok();
                    let Some(file) = st.files.get(&depot) else { continue };
                    let stored = |rev: u32| file.revisions.iter().find(|known| known.rev == rev).cloned();
                    let picked = pick.revisions(&st, &depot, file, asked.every).into_iter();
                    let picked = picked.map(|(rev, ..)| stored(rev).unwrap_or_else(|| file.head_revision()));
                    (file.head_type.clone(), picked.collect::<Vec<_>>())
                };
                one(&mut search, &depot, &kind, &revisions)?;
            }
        }
        let shown = [("argc", typed.as_str())];
        if known && !readable && exact {
            let words = "[%argc% - no|No] permission for operation on file(s).";
            send_message_line(search.stream, "554768753", words, &shown)?;
        } else if known && readable && !text {
            send_message_line(search.stream, "554768924", "[%argc% - no|No] file(s) of type %'text'%.", &shown)?;
        } else if !readable {
            let refusal = {
                let st = state.read_ok();
                // A deleted revision counts as no file.
                let empty = pick.files(&st).iter().all(|(depot, file)| pick.revisions(&st, depot, file, false).is_empty());
                pick.nothing_every(&st, client, !known && !plain && empty && !pick.files(&st).is_empty(), asked.every)
            };
            refuse(search.stream, &refusal)?;
        }
    }
    send_release(search.stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_means_what_other_servers_take_it_for() {
        let hits = |pattern: &str, line: &str| compile(pattern, false, false).unwrap().is_match(line.as_bytes());
        for (pattern, line) in [
            ("foo.bar", "a foo.bar"), ("^foo", "foo"), ("foo$", "a foo"), ("fo+|six", "six"), ("(ab)*", ""),
            (r"\<foo\>", "x-foo-y"), (r"\>", ""), (r"\.", "a.b"), ("[]f]", "]"), ("[^]a]", "b"), ("[a-]", "-"),
            ("[[:upper:]]", "u]"), (r"[\.]", r"\"), ("a|", "z"), ("()?", ""), ("a]b", "a]b"), ("é.é", "été"),
            (r"\w", "w"), ("x{1}", "x{1}"), ("^^a", "a"), (r"[a-b-c]", "c"),
        ] {
            assert!(hits(pattern, line), "{pattern} {line}");
        }
        for (pattern, line) in [
            (r"foo\.bar", "fooxbar"), (r"\<oo", "foo"), (r"foo\>", "foo_bar"), (r"fo\+", "foo"), ("x{1}", "x"),
            ("a^b", "ab"), (r"\d", "1"), ("[^a]", "a"), ("ONE", "one"), ("^.t", "été"), ("foo$", "foo\r"),
        ] {
            assert!(!hits(pattern, line), "{pattern} {line}");
        }
        for (pattern, error) in [
            ("[", "unmatched []"), ("[]", "unmatched []"), ("(a", "unmatched ()"), ("a)", "unmatched ()"),
            ("*", "?+* follows nothing"), ("a|*", "?+* follows nothing"), ("(a*)*", "*+ operand could be empty"),
            ("^+", "*+ operand could be empty"), ("a.*?b", "nested *?+"), (r"a\", r"trailing \"),
            ("[b-a]", "invalid [] range"), ("((((((((((a))))))))))", "too many ()"),
        ] {
            assert_eq!(compile(pattern, false, false).unwrap_err(), error, "{pattern}");
        }
        assert!(compile("a.b", true, true).unwrap().is_match(b"XA.B"));
        assert!(!compile("a.b", true, false).unwrap().is_match(b"axb"));
        // Upper case is compared, so this set has no `_`.
        assert!(!compile("[A-z]", false, true).unwrap().is_match(b"_"));
    }
}

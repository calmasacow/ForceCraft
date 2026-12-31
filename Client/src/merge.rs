//! Resolving with a server that leaves the decision to the client.
//!
//! The server compares the three versions and sends them as labelled pieces.
//! The client puts the result together, decides, and says what it did.

/// Which versions a piece belongs to.
const THEIRS: u32 = 2;
const YOURS: u32 = 4;
const RESULT: u32 = 8;
const CONFLICT: u32 = 16;
const ALL: u32 = 15;

/// What becomes of the workspace file.
#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    /// Leave the file and the conflict alone.
    Skip,
    /// Keep the file; the word tells the server how.
    Keep(&'static str),
    /// Replace the file with these bytes.
    Write(&'static str, Vec<u8>),
}

/// A merge while its pieces arrive.
pub struct Merge {
    /// Digest of the starting revision when the versions are not text, and only
    /// theirs is sent.
    whole: Option<String>,
    theirs: md5::Context,
    yours: md5::Context,
    result: Vec<u8>,
    limit: usize,
    /// Labels seen since the last piece common to all versions.
    seen: Vec<u32>,
    left: Vec<u8>,
    right: Vec<u8>,
    /// Changed places: yours, theirs, both, conflicting.
    counts: [usize; 4],
    too_big: bool,
}

impl Merge {
    /// `limit` is the largest result to hold in memory.
    pub fn new(whole: Option<String>, limit: usize) -> Self {
        Self {
            whole,
            theirs: md5::Context::new(),
            yours: md5::Context::new(),
            result: Vec::new(),
            limit,
            seen: Vec::new(),
            left: Vec::new(),
            right: Vec::new(),
            counts: [0; 4],
            too_big: false,
        }
    }

    pub fn piece(&mut self, bits: u32, data: &[u8]) {
        let held = self.result.len() + self.left.len() + self.right.len();
        if self.too_big || held.saturating_add(data.len()) > self.limit {
            self.too_big = true;
            return;
        }
        if self.whole.is_some() {
            self.theirs.consume(data);
            self.result.extend_from_slice(data);
            return;
        }
        if bits == ALL {
            self.end_place();
        } else {
            self.seen.push(bits);
        }
        if bits & THEIRS != 0 {
            self.theirs.consume(data);
        }
        if bits & YOURS != 0 {
            self.yours.consume(data);
        }
        if bits & CONFLICT != 0 {
            if bits & YOURS != 0 {
                self.left.extend_from_slice(data);
            }
            if bits & THEIRS != 0 {
                self.right.extend_from_slice(data);
            }
        } else if bits & RESULT != 0 {
            self.result.extend_from_slice(data);
        }
    }

    /// Counts the changed place that just ended and marks it if it conflicts.
    fn end_place(&mut self) {
        let seen = std::mem::take(&mut self.seen);
        if seen.is_empty() {
            return;
        }
        // A side changed something if a piece is not both there and in the base.
        let changed = |side: u32| {
            seen.iter()
                .any(|bits| (bits & side == 0) != (bits & 1 == 0))
        };
        let place = if seen.iter().any(|bits| bits & CONFLICT != 0) {
            let line_end = |out: &mut Vec<u8>| {
                if out.last().is_some_and(|last| *last != b'\n') {
                    out.push(b'\n');
                }
            };
            line_end(&mut self.result);
            self.result.extend_from_slice(b"<<<<<<< yours\n");
            self.result.append(&mut self.left);
            line_end(&mut self.result);
            self.result.extend_from_slice(b"=======\n");
            self.result.append(&mut self.right);
            line_end(&mut self.result);
            self.result.extend_from_slice(b">>>>>>> theirs\n");
            3
        } else {
            match (changed(YOURS), changed(THEIRS)) {
                (true, false) => 0,
                (false, true) => 1,
                _ => 2,
            }
        };
        self.counts[place] += 1;
    }

    /// Decides by `how` (`safe`, `auto` or `force`), given the digest of the
    /// workspace file. Also returns the line describing the comparison.
    pub fn finish(mut self, how: &str, local: &str) -> Result<(String, Decision), String> {
        if self.too_big {
            return Err("it is too large to merge here".to_string());
        }
        self.end_place();
        let hex = |context: md5::Context| format!("{:X}", context.compute());
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        let theirs = hex(self.theirs);
        let (kind, decision) = if let Some(base) = &self.whole {
            let (place, decision) = if same(local, &theirs) {
                (2, Decision::Keep("yours"))
            } else if same(local, base) {
                (1, Decision::Write("theirs", self.result))
            } else if same(&theirs, base) {
                (0, Decision::Keep("yours"))
            } else {
                (3, Decision::Skip)
            };
            self.counts[place] = 1;
            ("Non-text diff", decision)
        } else {
            if !same(local, &hex(self.yours)) {
                return Err("it changed during the merge; resolve it again".to_string());
            }
            let result = hex({
                let mut context = md5::Context::new();
                context.consume(&self.result);
                context
            });
            let [yours, from_them, _, conflicts] = self.counts;
            let decision = match how {
                "done" => Decision::Keep("edit"),
                "auto" if conflicts > 0 => Decision::Skip,
                "safe" if conflicts > 0 || (yours > 0 && from_them > 0) => Decision::Skip,
                "safe" | "auto" | "force" if same(&result, local) => Decision::Keep("yours"),
                "safe" | "auto" | "force" if same(&result, &theirs) => {
                    Decision::Write("theirs", self.result)
                }
                "auto" => Decision::Write("merged", self.result),
                "force" if conflicts == 0 => Decision::Write("merged", self.result),
                "force" => Decision::Write("edit", self.result),
                _ => Decision::Skip,
            };
            ("Diff chunks", decision)
        };
        let [yours, theirs, both, conflicts] = self.counts;
        Ok((
            format!(
                "{kind}: {yours} yours + {theirs} theirs + {both} both + {conflicts} conflicting"
            ),
            decision,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(text: &str) -> String {
        format!("{:X}", md5::compute(text))
    }

    fn run(pieces: &[(u32, &str)], how: &str, local: &str) -> Result<(String, Decision), String> {
        let mut merge = Merge::new(None, 1000);
        for (bits, data) in pieces {
            merge.piece(*bits, data.as_bytes());
        }
        merge.finish(how, &digest(local))
    }

    #[test]
    fn separate_changes_are_merged_and_only_safe_refuses() {
        // Each version drops line 2 or 8 of the base for its own.
        let pieces = [
            (15, "1\n"),
            (5, "2\n"),
            (10, "theirs\n"),
            (15, "3\n"),
            (3, "8\n"),
            (12, "mine\n"),
            (15, ""),
        ];
        let local = "1\n2\n3\nmine\n";
        let line = "Diff chunks: 1 yours + 1 theirs + 0 both + 0 conflicting".to_string();
        let merged = Decision::Write("merged", b"1\ntheirs\n3\nmine\n".to_vec());
        assert_eq!(run(&pieces, "auto", local), Ok((line.clone(), merged)));
        assert_eq!(
            run(&pieces, "safe", local),
            Ok((line.clone(), Decision::Skip))
        );
        assert_eq!(run(&pieces, "", local), Ok((line, Decision::Skip)));
        assert!(run(&pieces, "auto", "changed since").is_err());
    }

    #[test]
    fn one_sided_changes_name_the_side() {
        let theirs = [(15, "1\n"), (5, "2\n"), (10, "new\n")];
        let (line, decision) = run(&theirs, "safe", "1\n2\n").unwrap();
        assert_eq!(
            line,
            "Diff chunks: 0 yours + 1 theirs + 0 both + 0 conflicting"
        );
        assert_eq!(decision, Decision::Write("theirs", b"1\nnew\n".to_vec()));
        let yours = [(15, "1\n"), (12, "mine\n")];
        let (_, decision) = run(&yours, "safe", "1\nmine\n").unwrap();
        assert_eq!(decision, Decision::Keep("yours"));
        let both = [(15, "1\n"), (1, "2\n"), (14, "same\n")];
        let (line, decision) = run(&both, "auto", "1\nsame\n").unwrap();
        assert_eq!(
            line,
            "Diff chunks: 0 yours + 0 theirs + 1 both + 0 conflicting"
        );
        assert_eq!(decision, Decision::Keep("yours"));
    }

    #[test]
    fn conflicts_are_marked_only_when_forced() {
        let pieces = [
            (15, "4\n"),
            (17, "5\n"),
            (26, "theirs"),
            (28, "mine\n"),
            (15, "6\n"),
        ];
        let local = "4\nmine\n6\n";
        assert_eq!(run(&pieces, "auto", local).unwrap().1, Decision::Skip);
        let marked = b"4\n<<<<<<< yours\nmine\n=======\ntheirs\n>>>>>>> theirs\n6\n";
        let (line, decision) = run(&pieces, "force", local).unwrap();
        assert_eq!(
            line,
            "Diff chunks: 0 yours + 0 theirs + 0 both + 1 conflicting"
        );
        assert_eq!(decision, Decision::Write("edit", marked.to_vec()));
        // The user has merged it already.
        assert_eq!(
            run(&pieces, "done", local).unwrap().1,
            Decision::Keep("edit")
        );
    }

    #[test]
    fn other_files_are_replaced_only_when_unchanged_here() {
        let run = |base: &str, theirs: &str, local: &str| {
            let mut merge = Merge::new(Some(digest(base)), 1000);
            merge.piece(0, theirs.as_bytes());
            merge.finish("force", &digest(local)).unwrap().1
        };
        assert_eq!(run("a", "b", "a"), Decision::Write("theirs", b"b".to_vec()));
        assert_eq!(run("a", "b", "b"), Decision::Keep("yours"));
        assert_eq!(run("a", "a", "c"), Decision::Keep("yours"));
        assert_eq!(run("a", "b", "c"), Decision::Skip);
    }

    #[test]
    fn a_merge_beyond_the_limit_is_refused() {
        let mut merge = Merge::new(None, 4);
        merge.piece(15, b"12345");
        assert!(merge.finish("auto", &digest("12345")).is_err());
    }
}

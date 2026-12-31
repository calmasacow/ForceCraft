//! Three-way text merge (diff3).
//!
//! The server owns resolve records but the reference performs text merges on
//! the client. This module provides the shared line-based engine the server
//! needs for local-workspace `resolve -am`, for `resolve -as` chunk statistics
//! and for deciding whether an automatic merge is possible at all.
//!
//! The engine is deliberately conservative:
//! - inputs are treated as arbitrary bytes split at `\n`; line endings are
//!   preserved and nothing is re-encoded,
//! - two changes that touch the same base lines conflict and produce standard
//!   conflict markers rather than guessing,
//! - adjacent but non-overlapping edits from the two sides both apply,
//! - parts of a long input in which no equal lines can be found within bounds
//!   count as one replacement (safe, less helpful).

/// Refuse to diff/merge beyond this many lines per input.
pub const MAX_MERGE_LINES: usize = 200_000;

/// Counts used by the reference `resolve -as` output:
/// `Diff chunks: N yours + N theirs + N both + N conflicting`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MergeStats {
    pub yours: usize,
    pub theirs: usize,
    pub both: usize,
    pub conflicting: usize,
}

impl MergeStats {
    pub fn reference_line(&self) -> String {
        format!(
            "Diff chunks: {} yours + {} theirs + {} both + {} conflicting",
            self.yours, self.theirs, self.both, self.conflicting
        )
    }
}

#[derive(Clone, Debug)]
pub struct MergeResult {
    /// Merged bytes, including conflict markers when `conflict` is true.
    pub merged: Vec<u8>,
    pub stats: MergeStats,
    pub conflict: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionKind {
    Same,
    Yours,
    Theirs,
    /// Both sides made the same change.
    Both,
    Conflict,
}

/// A stretch of the three texts, as lines. An unchanged side repeats the base.
#[derive(Clone, Debug)]
pub struct Region {
    pub kind: RegionKind,
    pub base: Vec<Vec<u8>>,
    pub yours: Vec<Vec<u8>>,
    pub theirs: Vec<Vec<u8>>,
}

#[derive(Clone, Debug)]
struct Change {
    /// Base range replaced by `lines` (empty range = insertion).
    start: usize,
    end: usize,
    lines: Vec<Vec<u8>>,
}

/// Merge `yours` and `theirs` against their common `base`.
///
/// Returns `Err` only when an input exceeds [`MAX_MERGE_LINES`]; overlapping
/// edits are not an error, they produce conflict markers and `conflict: true`.
pub fn merge(base: &[u8], yours: &[u8], theirs: &[u8]) -> Result<MergeResult, String> {
    let base_lines = split_lines(base);
    let yours_lines = split_lines(yours);
    let theirs_lines = split_lines(theirs);
    for (name, count) in [
        ("base", base_lines.len()),
        ("workspace", yours_lines.len()),
        ("source", theirs_lines.len()),
    ] {
        if count > MAX_MERGE_LINES {
            return Err(format!(
                "{name} has {count} lines; the merge limit is {MAX_MERGE_LINES}"
            ));
        }
    }

    if yours == base && theirs == base {
        return Ok(MergeResult {
            merged: base.to_vec(),
            stats: MergeStats::default(),
            conflict: false,
        });
    }
    if yours == base {
        return Ok(MergeResult {
            merged: theirs.to_vec(),
            stats: MergeStats {
                theirs: 1,
                ..MergeStats::default()
            },
            conflict: false,
        });
    }
    if theirs == base {
        return Ok(MergeResult {
            merged: yours.to_vec(),
            stats: MergeStats {
                yours: 1,
                ..MergeStats::default()
            },
            conflict: false,
        });
    }
    if yours == theirs {
        return Ok(MergeResult {
            merged: yours.to_vec(),
            stats: MergeStats {
                both: 1,
                ..MergeStats::default()
            },
            conflict: false,
        });
    }

    let mut out: Vec<u8> = Vec::with_capacity(base.len().max(yours.len()).max(theirs.len()));
    let mut stats = MergeStats::default();
    for region in walk(&base_lines, &yours_lines, &theirs_lines) {
        match region.kind {
            RegionKind::Same => append_lines(&mut out, &region.base),
            RegionKind::Yours => {
                append_lines(&mut out, &region.yours);
                stats.yours += 1;
            }
            RegionKind::Theirs => {
                append_lines(&mut out, &region.theirs);
                stats.theirs += 1;
            }
            RegionKind::Both => {
                append_lines(&mut out, &region.yours);
                stats.both += 1;
            }
            RegionKind::Conflict => {
                push_conflict(&mut out, &region.yours, &region.theirs);
                stats.conflicting += 1;
            }
        }
    }
    let conflict = stats.conflicting > 0;
    Ok(MergeResult {
        merged: out,
        stats,
        conflict,
    })
}

/// The three texts cut into parts, for a client that merges them itself.
pub fn regions(base: &[u8], yours: &[u8], theirs: &[u8]) -> Result<Vec<Region>, String> {
    let sides = [base, yours, theirs].map(split_lines);
    if let Some(side) = sides.iter().find(|side| side.len() > MAX_MERGE_LINES) {
        return Err(format!("{} lines; the merge limit is {MAX_MERGE_LINES}", side.len()));
    }
    Ok(walk(&sides[0], &sides[1], &sides[2]))
}

fn walk(base_lines: &[Vec<u8>], yours_lines: &[Vec<u8>], theirs_lines: &[Vec<u8>]) -> Vec<Region> {
    let yours_changes = diff_changes(base_lines, yours_lines);
    let theirs_changes = diff_changes(base_lines, theirs_lines);

    let mut out: Vec<Region> = Vec::new();
    let mut push = |kind, base: &[Vec<u8>], yours: &[Vec<u8>], theirs: &[Vec<u8>]| {
        let (base, yours, theirs) = (base.to_vec(), yours.to_vec(), theirs.to_vec());
        out.push(Region { kind, base, yours, theirs });
    };
    let mut pos = 0usize;
    let mut i = 0usize;
    let mut j = 0usize;

    while i < yours_changes.len() || j < theirs_changes.len() {
        let next_yours = yours_changes
            .get(i)
            .map(|change| change.start)
            .unwrap_or(usize::MAX);
        let next_theirs = theirs_changes
            .get(j)
            .map(|change| change.start)
            .unwrap_or(usize::MAX);
        let next = next_yours.min(next_theirs);
        if next == usize::MAX {
            break;
        }
        if next > pos {
            let same = &base_lines[pos..next];
            push(RegionKind::Same, same, same, same);
            pos = next;
        }

        // Insertions at the same base point are handled before replacements so
        // their position relative to the following line is preserved.
        let yours_insert = yours_changes
            .get(i)
            .map(|change| change.start == pos && change.end == pos)
            .unwrap_or(false);
        let theirs_insert = theirs_changes
            .get(j)
            .map(|change| change.start == pos && change.end == pos)
            .unwrap_or(false);
        if yours_insert || theirs_insert {
            if yours_insert && theirs_insert {
                if yours_changes[i].lines == theirs_changes[j].lines {
                    push(RegionKind::Both, &[], &yours_changes[i].lines, &theirs_changes[j].lines);
                } else {
                    push(RegionKind::Conflict, &[], &yours_changes[i].lines, &theirs_changes[j].lines);
                }
                i += 1;
                j += 1;
            } else if yours_insert {
                push(RegionKind::Yours, &[], &yours_changes[i].lines, &[]);
                i += 1;
            } else {
                push(RegionKind::Theirs, &[], &[], &theirs_changes[j].lines);
                j += 1;
            }
            continue;
        }

        let (yours_change, theirs_change) = match (yours_changes.get(i), theirs_changes.get(j)) {
            (Some(yours_change), Some(theirs_change)) => (yours_change, theirs_change),
            (Some(yours_change), None) => {
                let old = &base_lines[yours_change.start..yours_change.end];
                push(RegionKind::Yours, old, &yours_change.lines, old);
                pos = yours_change.end.max(pos);
                i += 1;
                continue;
            }
            (None, Some(theirs_change)) => {
                let old = &base_lines[theirs_change.start..theirs_change.end];
                push(RegionKind::Theirs, old, old, &theirs_change.lines);
                pos = theirs_change.end.max(pos);
                j += 1;
                continue;
            }
            (None, None) => break,
        };

        if !overlaps(yours_change, theirs_change) {
            if yours_change.start <= theirs_change.start {
                let old = &base_lines[yours_change.start..yours_change.end];
                push(RegionKind::Yours, old, &yours_change.lines, old);
                pos = yours_change.end.max(pos);
                i += 1;
            } else {
                let old = &base_lines[theirs_change.start..theirs_change.end];
                push(RegionKind::Theirs, old, old, &theirs_change.lines);
                pos = theirs_change.end.max(pos);
                j += 1;
            }
            continue;
        }

        // Overlapping edits: grow one region and compare each side's result.
        let mut start = yours_change.start.min(theirs_change.start);
        let mut end = yours_change.end.max(theirs_change.end);
        let yours_first = i;
        let theirs_first = j;
        i += 1;
        j += 1;
        loop {
            let mut grew = false;
            while let Some(change) = yours_changes.get(i) {
                if overlaps_span(start, end, change) {
                    start = start.min(change.start);
                    end = end.max(change.end);
                    i += 1;
                    grew = true;
                } else {
                    break;
                }
            }
            while let Some(change) = theirs_changes.get(j) {
                if overlaps_span(start, end, change) {
                    start = start.min(change.start);
                    end = end.max(change.end);
                    j += 1;
                    grew = true;
                } else {
                    break;
                }
            }
            if !grew {
                break;
            }
        }
        let yours_region =
            region_content(base_lines, &yours_changes, yours_first, i, start, end);
        let theirs_region =
            region_content(base_lines, &theirs_changes, theirs_first, j, start, end);
        let kind = if yours_region == theirs_region {
            RegionKind::Both
        } else {
            RegionKind::Conflict
        };
        push(kind, &base_lines[start..end], &yours_region, &theirs_region);
        pos = end;
    }

    if pos < base_lines.len() {
        let same = &base_lines[pos..];
        push(RegionKind::Same, same, same, same);
    }

    out
}

fn split_lines(data: &[u8]) -> Vec<Vec<u8>> {
    if data.is_empty() {
        return Vec::new();
    }
    data.split_inclusive(|byte| *byte == b'\n')
        .map(|line| line.to_vec())
        .collect()
}

fn diff_changes(base: &[Vec<u8>], variant: &[Vec<u8>]) -> Vec<Change> {
    if base == variant {
        return Vec::new();
    }
    let mut prefix = 0usize;
    while prefix < base.len()
        && prefix < variant.len()
        && base[prefix] == variant[prefix]
    {
        prefix += 1;
    }
    let max_suffix = base.len().min(variant.len()).saturating_sub(prefix);
    let mut suffix = 0usize;
    while suffix < max_suffix
        && base[base.len() - 1 - suffix] == variant[variant.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let base_mid = &base[prefix..base.len() - suffix];
    let variant_mid = &variant[prefix..variant.len() - suffix];
    if base_mid.is_empty() && variant_mid.is_empty() {
        return Vec::new();
    }
    if base_mid.is_empty() {
        return vec![Change {
            start: prefix,
            end: prefix,
            lines: variant_mid.to_vec(),
        }];
    }
    if variant_mid.is_empty() {
        return vec![Change {
            start: prefix,
            end: base.len() - suffix,
            lines: Vec::new(),
        }];
    }
    let (rows, columns) = (base_mid.len(), variant_mid.len());
    let mut matches = crate::linediff::matches(base_mid, variant_mid);
    matches.push((rows, columns));

    let mut changes = Vec::new();
    let (mut base_pos, mut variant_pos) = (0usize, 0usize);
    for &(match_base, match_variant) in &matches {
        if match_base > base_pos || match_variant > variant_pos {
            changes.push(Change {
                start: prefix + base_pos,
                end: prefix + match_base,
                lines: variant_mid[variant_pos..match_variant].to_vec(),
            });
        }
        if match_base == rows && match_variant == columns {
            break;
        }
        base_pos = match_base + 1;
        variant_pos = match_variant + 1;
    }
    changes
}

fn overlaps(left: &Change, right: &Change) -> bool {
    let left_insert = left.start == left.end;
    let right_insert = right.start == right.end;
    match (left_insert, right_insert) {
        (true, true) => left.start == right.start,
        (true, false) => right.start < left.start && left.start < right.end,
        (false, true) => left.start < right.start && right.start < left.end,
        (false, false) => left.start < right.end && right.start < left.end,
    }
}

fn overlaps_span(start: usize, end: usize, change: &Change) -> bool {
    if start == end {
        change.start == start && change.end == start
    } else {
        change.start < end && change.end > start
    }
}

fn region_content(
    base: &[Vec<u8>],
    changes: &[Change],
    first: usize,
    last: usize,
    start: usize,
    end: usize,
) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = Vec::new();
    let mut pos = start;
    for change in &changes[first..last] {
        if change.start > pos {
            out.extend_from_slice(&base[pos..change.start]);
        }
        out.extend_from_slice(&change.lines);
        pos = change.end.max(pos);
    }
    if pos < end {
        out.extend_from_slice(&base[pos..end]);
    }
    out
}

fn append_lines(out: &mut Vec<u8>, lines: &[Vec<u8>]) {
    for line in lines {
        out.extend_from_slice(line);
    }
}

fn ensure_newline(out: &mut Vec<u8>) {
    if !out.is_empty() && out.last() != Some(&b'\n') {
        out.push(b'\n');
    }
}

fn push_conflict(out: &mut Vec<u8>, yours: &[Vec<u8>], theirs: &[Vec<u8>]) {
    ensure_newline(out);
    out.extend_from_slice(b"<<<<<<< yours\n");
    append_lines(out, yours);
    ensure_newline(out);
    out.extend_from_slice(b"=======\n");
    append_lines(out, theirs);
    ensure_newline(out);
    out.extend_from_slice(b">>>>>>> theirs\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(base: &str, yours: &str, theirs: &str) -> (String, MergeStats, bool) {
        let result = merge(base.as_bytes(), yours.as_bytes(), theirs.as_bytes()).unwrap();
        (
            String::from_utf8(result.merged).unwrap(),
            result.stats,
            result.conflict,
        )
    }

    #[test]
    fn independent_edits_merge_without_conflict() {
        let (merged, stats, conflict) = run("a\nb\nc\n", "a\nB\nc\n", "a\nb\nC\n");
        assert_eq!(merged, "a\nB\nC\n");
        assert!(!conflict);
        assert_eq!(stats.yours, 1);
        assert_eq!(stats.theirs, 1);
        assert_eq!(stats.conflicting, 0);
    }

    #[test]
    fn overlapping_edits_produce_markers() {
        let (merged, stats, conflict) = run("a\nb\nc\n", "a\nY\nc\n", "a\nT\nc\n");
        assert!(conflict);
        assert!(merged.contains("<<<<<<< yours\n"));
        assert!(merged.contains("Y\n"));
        assert!(merged.contains("=======\n"));
        assert!(merged.contains("T\n"));
        assert!(merged.contains(">>>>>>> theirs\n"));
        assert_eq!(stats.conflicting, 1);
    }

    #[test]
    fn distant_edits_of_a_long_file_do_not_conflict() {
        let text = |skip: usize, change: usize| -> String {
            (0..20_000)
                .filter(|n| *n != skip)
                .map(|n| if n == change { "new\n".into() } else { format!("{n}\n") })
                .collect()
        };
        let none = usize::MAX;
        // Each side has two changes far apart, so trimming the ends is not enough.
        let base = text(none, none);
        let yours = text(10, 15_000);
        let theirs = text(100, 19_000);
        let (merged, stats, conflict) = run(&base, &yours, &theirs);
        assert!(!conflict);
        assert_eq!((stats.yours, stats.theirs), (2, 2));
        let wanted: String = (0..20_000)
            .filter(|n| *n != 10 && *n != 100)
            .map(|n| match n {
                15_000 | 19_000 => "new\n".into(),
                n => format!("{n}\n"),
            })
            .collect();
        assert!(merged == wanted);
    }

    #[test]
    fn identical_edits_merge_once() {
        let (merged, stats, conflict) = run("a\nb\nc\n", "a\nX\nc\n", "a\nX\nc\n");
        assert_eq!(merged, "a\nX\nc\n");
        assert!(!conflict);
        assert_eq!(stats.both, 1);
        assert_eq!(stats.conflicting, 0);
    }

    #[test]
    fn insertions_at_different_points_both_apply() {
        let (merged, stats, conflict) = run("a\nb\n", "a\nY\nb\n", "a\nb\nT\n");
        assert_eq!(merged, "a\nY\nb\nT\n");
        assert!(!conflict);
        assert_eq!(stats.yours, 1);
        assert_eq!(stats.theirs, 1);
    }

    #[test]
    fn insertions_at_the_same_point_conflict() {
        let (merged, stats, conflict) = run("a\nb\n", "a\nY\nb\n", "a\nT\nb\n");
        assert!(conflict);
        assert!(merged.contains("Y\n"));
        assert!(merged.contains("T\n"));
        assert_eq!(stats.conflicting, 1);
    }

    #[test]
    fn unchanged_sides_short_circuit() {
        let (merged, stats, conflict) = run("a\nb\n", "a\nb\n", "a\nT\n");
        assert_eq!(merged, "a\nT\n");
        assert!(!conflict);
        assert_eq!(stats.theirs, 1);
        assert_eq!(stats.yours, 0);

        let (merged, stats, conflict) = run("a\nb\n", "a\nY\n", "a\nb\n");
        assert_eq!(merged, "a\nY\n");
        assert_eq!(stats.yours, 1);
        assert!(!conflict);
    }

    #[test]
    fn deletion_against_edit_conflicts() {
        let (merged, stats, conflict) = run("a\nb\nc\n", "a\nc\n", "a\nB\nc\n");
        assert!(conflict);
        assert!(merged.contains("<<<<<<< yours\n=======\nB\n"));
        assert_eq!(stats.conflicting, 1);
    }

    #[test]
    fn no_trailing_newline_is_preserved() {
        let (merged, _, conflict) = run("a\nb", "a\nY", "a\nb");
        assert_eq!(merged, "a\nY");
        assert!(!conflict);
    }

    #[test]
    fn multiple_hunks_on_both_sides_apply() {
        let (merged, stats, conflict) = run(
            "a\nb\nc\nd\ne\n",
            "a\nB\nc\nD\ne\n",
            "a\nb\nC\nd\nE\n",
        );
        assert_eq!(merged, "a\nB\nC\nD\nE\n");
        assert!(!conflict);
        assert_eq!(stats.yours, 2);
        assert_eq!(stats.theirs, 2);
    }

    #[test]
    fn crlf_lines_keep_their_endings() {
        let (merged, _, conflict) = run("a\r\nb\r\n", "a\r\nY\r\n", "a\r\nb\r\n");
        assert_eq!(merged, "a\r\nY\r\n");
        assert!(!conflict);
    }

    #[test]
    fn identical_insertions_count_as_both() {
        let (merged, stats, conflict) = run("a\nb\n", "a\nX\nb\n", "a\nX\nb\n");
        assert_eq!(merged, "a\nX\nb\n");
        assert!(!conflict);
        assert_eq!(stats.both, 1);
    }

    #[test]
    fn reference_stats_line_is_stable() {
        let stats = MergeStats {
            yours: 1,
            theirs: 2,
            both: 3,
            conflicting: 4,
        };
        assert_eq!(
            stats.reference_line(),
            "Diff chunks: 1 yours + 2 theirs + 3 both + 4 conflicting"
        );
    }

    #[test]
    fn oversized_inputs_are_refused() {
        let big = vec![b'x'; 1];
        let mut base = Vec::new();
        for _ in 0..(MAX_MERGE_LINES + 1) {
            base.extend_from_slice(&big);
            base.push(b'\n');
        }
        assert!(merge(&base, b"a\n", b"b\n").is_err());
    }
}

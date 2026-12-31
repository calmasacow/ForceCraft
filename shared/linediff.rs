//! Line differences for the client, the server and the desktop windows.

use std::collections::HashMap;
use std::hash::Hash;
use std::ops::Range;

/// Largest table of line pairs. Longer inputs are split first.
const MAX_TABLE: usize = 4_000_000;
/// All the work spent on one long input, in the same unit.
const MAX_WORK: usize = 100_000_000;
const NO_NEWLINE: &str = "\\ No newline at end of file\n";

/// Pairs of equal lines, both sides in rising order: the longest common
/// subsequence. Of long inputs, lines that occur once on each side are paired
/// first and the rest is looked for between them.
///
/// ponytail: a block still too long then counts as replaced as a whole. Myers'
/// algorithm would find more there.
pub fn matches<T: Eq + Hash>(a: &[T], b: &[T]) -> Vec<(usize, usize)> {
    let mut seen = HashMap::new();
    let (a, b) = (number(a, &mut seen), number(b, &mut seen));
    let mut out = Vec::new();
    let mut work = MAX_WORK;
    let mut blocks = vec![(0..a.len(), 0..b.len())];
    while let Some((mut x, mut y)) = blocks.pop() {
        let cells = x.len().saturating_mul(y.len());
        if cells <= MAX_TABLE {
            if cells <= work {
                work -= cells;
                table(&a, &b, x, y, &mut out);
            }
            continue;
        }
        let whole = x.len() + y.len();
        while !x.is_empty() && !y.is_empty() && a[x.start] == b[y.start] {
            out.push((x.start, y.start));
            x.start += 1;
            y.start += 1;
        }
        while !x.is_empty() && !y.is_empty() && a[x.end - 1] == b[y.end - 1] {
            x.end -= 1;
            y.end -= 1;
            out.push((x.end, y.end));
        }
        if x.len() + y.len() < whole {
            blocks.push((x, y));
            continue;
        }
        if whole > work {
            continue;
        }
        work -= whole;
        let common = anchors(&a, &b, &x, &y);
        if common.is_empty() && x.len() == y.len() {
            out.extend(x.zip(y).filter(|(i, j)| a[*i] == b[*j]));
            continue;
        }
        if common.is_empty() {
            continue;
        }
        let (mut i, mut j) = (x.start, y.start);
        for (next_i, next_j) in common {
            out.push((next_i, next_j));
            blocks.push((i..next_i, j..next_j));
            (i, j) = (next_i + 1, next_j + 1);
        }
        blocks.push((i..x.end, j..y.end));
    }
    out.sort_unstable();
    out
}

/// Equal lines get equal numbers.
fn number<'a, T: Eq + Hash>(lines: &'a [T], seen: &mut HashMap<&'a T, u32>) -> Vec<u32> {
    let id = |line| {
        let next = seen.len() as u32;
        *seen.entry(line).or_insert(next)
    };
    lines.iter().map(id).collect()
}

fn table(a: &[u32], b: &[u32], x: Range<usize>, y: Range<usize>, out: &mut Vec<(usize, usize)>) {
    let (n, m) = (x.len(), y.len());
    if n == 0 || m == 0 {
        return;
    }
    let at = |i: usize, j: usize| i * (m + 1) + j;
    let same = |i: usize, j: usize| a[x.start + i] == b[y.start + j];
    let mut best = vec![0u32; (n + 1) * (m + 1)];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            best[at(i, j)] = if same(i, j) {
                best[at(i + 1, j + 1)] + 1
            } else {
                best[at(i + 1, j)].max(best[at(i, j + 1)])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if same(i, j) {
            out.push((x.start + i, y.start + j));
            i += 1;
            j += 1;
        } else if best[at(i + 1, j)] >= best[at(i, j + 1)] {
            i += 1;
        } else {
            j += 1;
        }
    }
}

/// Lines that occur exactly once in each block and keep their order.
fn anchors(a: &[u32], b: &[u32], x: &Range<usize>, y: &Range<usize>) -> Vec<(usize, usize)> {
    // How often and where, on each side.
    let mut found: HashMap<u32, [(u32, usize); 2]> = HashMap::new();
    for (side, lines, range) in [(0, a, x), (1, b, y)] {
        for at in range.clone() {
            let place = &mut found.entry(lines[at]).or_default()[side];
            *place = (place.0 + 1, at);
        }
    }
    let mut pairs: Vec<(usize, usize)> = found
        .into_values()
        .filter(|[left, right]| left.0 == 1 && right.0 == 1)
        .map(|[left, right]| (left.1, right.1))
        .collect();
    pairs.sort_unstable();
    // The longest run that rises on the right too. `tails[k]` ends the best run
    // of k + 1 pairs so far.
    let mut tails: Vec<usize> = Vec::new();
    let mut before = vec![usize::MAX; pairs.len()];
    for ix in 0..pairs.len() {
        let len = tails.partition_point(|tail| pairs[*tail].1 < pairs[ix].1);
        if len > 0 {
            before[ix] = tails[len - 1];
        }
        tails.truncate(len.max(tails.len()));
        match tails.get_mut(len) {
            Some(tail) => *tail = ix,
            None => tails.push(ix),
        }
    }
    let mut run = Vec::new();
    let mut at = tails.last().copied().unwrap_or(usize::MAX);
    while at != usize::MAX {
        run.push(pairs[at]);
        at = before[at];
    }
    run.reverse();
    run
}

/// Both sides as one list: ' ' for a line of both, '-' for one of `a` only, '+'
/// for one of `b` only. Lines that were taken out come before their replacement.
pub fn script<'a, T: Eq + Hash>(a: &'a [T], b: &'a [T]) -> Vec<(char, &'a T)> {
    let mut out = Vec::with_capacity(a.len().max(b.len()));
    let (mut i, mut j) = (0, 0);
    let mut upto = |to_i: usize, to_j: usize, out: &mut Vec<(char, &'a T)>| {
        out.extend(a[i..to_i].iter().map(|line| ('-', line)));
        out.extend(b[j..to_j].iter().map(|line| ('+', line)));
        (i, j) = (to_i + 1, to_j + 1);
    };
    for (next_i, next_j) in matches(a, b) {
        upto(next_i, next_j, &mut out);
        out.push((' ', &a[next_i]));
    }
    upto(a.len(), b.len(), &mut out);
    out
}

/// One line without its end. A carriage return stays part of the text, so CRLF
/// and LF differ; a missing newline at the end of the file alone does not.
#[derive(Clone, Copy)]
struct Line<'a> {
    text: &'a str,
    ended: bool,
}

impl PartialEq for Line<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}

impl Eq for Line<'_> {}

impl Hash for Line<'_> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.text.hash(state);
    }
}

fn split(text: &str) -> Vec<Line<'_>> {
    text.split_inclusive('\n')
        .map(|line| Line {
            text: line.strip_suffix('\n').unwrap_or(line),
            ended: line.ends_with('\n'),
        })
        .collect()
}

/// The differences between two texts in the usual formats: unified with three
/// lines of context, or the older one with `3c3` and `<`, `>`.
pub fn diff_text(old: &str, new: &str, unified: bool) -> String {
    let (a, b) = (split(old), split(new));
    let script = script(&a, &b);
    if unified {
        unified_hunks(&script)
    } else {
        normal_hunks(&script)
    }
}

fn normal_hunks(script: &[(char, &Line<'_>)]) -> String {
    let span = |start: usize, count: usize| match count {
        1 => start.to_string(),
        _ => format!("{start},{}", start + count - 1),
    };
    let mut out = String::new();
    // Lines before the next hunk.
    let (mut old, mut new) = (0, 0);
    let mut rest = script;
    while let Some((tag, _)) = rest.first() {
        if *tag == ' ' {
            (old, new) = (old + 1, new + 1);
            rest = &rest[1..];
            continue;
        }
        let end = rest.iter().position(|(tag, _)| *tag == ' ');
        let (hunk, after) = rest.split_at(end.unwrap_or(rest.len()));
        let gone = hunk.iter().filter(|(tag, _)| *tag == '-').count();
        let come = hunk.len() - gone;
        out.push_str(&match (gone, come) {
            (_, 0) => format!("{}d{new}\n", span(old + 1, gone)),
            (0, _) => format!("{old}a{}\n", span(new + 1, come)),
            _ => format!("{}c{}\n", span(old + 1, gone), span(new + 1, come)),
        });
        for (ix, (tag, line)) in hunk.iter().enumerate() {
            if ix == gone && gone > 0 {
                out.push_str("---\n");
            }
            out.push_str(if *tag == '-' { "< " } else { "> " });
            out.push_str(line.text);
            // Without a newline the next line follows at once, as in the
            // reference client.
            if line.ended {
                out.push('\n');
            }
        }
        (old, new) = (old + gone, new + come);
        rest = after;
    }
    out
}

fn unified_hunks(script: &[(char, &Line<'_>)]) -> String {
    let mut hunks: Vec<Range<usize>> = Vec::new();
    for ix in (0..script.len()).filter(|ix| script[*ix].0 != ' ') {
        let (start, end) = (ix.saturating_sub(3), (ix + 4).min(script.len()));
        match hunks.last_mut() {
            Some(last) if start <= last.end => last.end = end,
            _ => hunks.push(start..end),
        }
    }
    let count = |part: &[(char, &Line<'_>)], other: char| {
        part.iter().filter(|(tag, _)| *tag != other).count()
    };
    let mut out = String::new();
    // Lines before the hunk, on each side.
    let (mut old, mut new, mut done) = (0, 0, 0);
    for hunk in hunks {
        let (before, part) = (&script[done..hunk.start], &script[hunk.clone()]);
        (old, new) = (old + count(before, '+'), new + count(before, '-'));
        let (olds, news) = (count(part, '+'), count(part, '-'));
        // An empty side names the line before it.
        let start = |before: usize, lines: usize| before + usize::from(lines > 0);
        let (first, second) = (start(old, olds), start(new, news));
        out.push_str(&format!("@@ -{first},{olds} +{second},{news} @@\n"));
        for (tag, line) in part {
            out.push(*tag);
            out.push_str(line.text);
            out.push('\n');
            if !line.ended && *tag != ' ' {
                out.push_str(NO_NEWLINE);
            }
        }
        (old, new, done) = (old + olds, new + news, hunk.end);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: impl IntoIterator<Item = u32>) -> String {
        lines.into_iter().map(|n| format!("{n}\n")).collect()
    }

    /// Whether the pairs rise on both sides and are equal lines.
    fn check(a: &[u32], b: &[u32]) -> usize {
        let pairs = matches(a, b);
        assert!(pairs.iter().all(|(i, j)| a[*i] == b[*j]));
        assert!(pairs.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1));
        pairs.len()
    }

    #[test]
    fn a_small_change_in_a_long_file_stays_small() {
        let old = text(0..30_000);
        let edited = (0..30_000).filter(|n| *n != 5).map(|n| match n {
            12_000 => 99_999,
            n => n,
        });
        let new = text(edited.chain([7, 7]));
        let said = diff_text(&old, &new, false);
        assert_eq!(
            said,
            "6d5\n< 5\n12001c12000\n< 12000\n---\n> 99999\n30000a30000,30001\n> 7\n> 7\n"
        );
        let said = diff_text(&old, &new, true);
        assert!(
            said.starts_with("@@ -3,7 +3,6 @@\n 2\n 3\n 4\n-5\n 6\n"),
            "{said}"
        );
        assert_eq!(said.lines().count(), 8 + 9 + 6);
    }

    #[test]
    fn long_inputs_without_unique_lines_are_still_matched() {
        // Every line occurs often; only the ends and the positions help.
        let a: Vec<u32> = (0..9_000).map(|n| n % 7).collect();
        let mut b = a.clone();
        b[4_000] = 50;
        b[6_000] = 51;
        assert_eq!(check(&a, &b), 8_998);
        b.remove(5_000);
        assert!(check(&a, &b) >= 6_999);
        // Blocks that swapped places: one of them is kept.
        let a: Vec<u32> = (0..20_000).collect();
        let b: Vec<u32> = (8_000..20_000).chain(0..8_000).collect();
        assert_eq!(check(&a, &b), 12_000);
        assert_eq!(check(&a, &[]), 0);
    }

    #[test]
    fn nothing_in_common_is_one_change() {
        let (a, b): (Vec<u32>, Vec<u32>) = ((0..5_000).collect(), (5_000..11_000).collect());
        assert_eq!(check(&a, &b), 0);
        let said = diff_text(&text(a), &text(b), false);
        assert!(said.starts_with("1,5000c1,6000\n< 0\n"));
        assert_eq!(diff_text("a\n", "a\n", true), "");
        assert_eq!(diff_text("", "a\n", true), "@@ -0,0 +1,1 @@\n+a\n");
        assert_eq!(diff_text("a\nb\n", "a\n", false), "2d1\n< b\n");
    }
}

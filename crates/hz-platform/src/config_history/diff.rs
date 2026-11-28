//! Line differences between two versions of a configuration file, as hunks
//! with context (the unified diff `git diff` prints).

use serde::Serialize;

/// Above this many line pairs the files are shown as removed and added
/// whole instead of aligned (configuration files are far smaller).
const MAX_CELLS: usize = 4_000_000;

/// How a file changed between two records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FileChange {
    Added,
    Removed,
    Modified,
}

impl FileChange {
    pub const fn as_str(self) -> &'static str {
        match self {
            FileChange::Added => "added",
            FileChange::Removed => "removed",
            FileChange::Modified => "modified",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffLineKind {
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub text: String,
}

/// One run of changes with up to three unchanged lines around it. Line
/// numbers are 1-based; a side with no lines gives the line before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffHunk {
    pub old_start: usize,
    pub old_lines: usize,
    pub new_start: usize,
    pub new_lines: usize,
    pub lines: Vec<DiffLine>,
}

/// One file of a record compared with the record before it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiff {
    /// The file's name in the history.
    pub file: String,
    pub change: FileChange,
    pub hunks: Vec<DiffHunk>,
}

impl FileDiff {
    /// The unified diff an operator reads (`git diff` style).
    pub fn to_unified(&self) -> String {
        let (old, new) = match self.change {
            FileChange::Added => ("/dev/null".to_owned(), format!("b/{}", self.file)),
            FileChange::Removed => (format!("a/{}", self.file), "/dev/null".to_owned()),
            FileChange::Modified => (format!("a/{}", self.file), format!("b/{}", self.file)),
        };
        let mut out = format!("--- {old}\n+++ {new}\n");
        for hunk in &self.hunks {
            out.push_str(&format!(
                "@@ -{},{} +{},{} @@\n",
                hunk.old_start, hunk.old_lines, hunk.new_start, hunk.new_lines
            ));
            for line in &hunk.lines {
                let mark = match line.kind {
                    DiffLineKind::Context => ' ',
                    DiffLineKind::Added => '+',
                    DiffLineKind::Removed => '-',
                };
                out.push(mark);
                out.push_str(&line.text);
                out.push('\n');
            }
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Equal(usize, usize),
    Delete(usize),
    Insert(usize),
}

/// The edit script from `old` to `new` (longest common subsequence after
/// the common head and tail are set aside).
fn edit_script(old: &[&str], new: &[&str]) -> Vec<Op> {
    let (n, m) = (old.len(), new.len());
    let mut head = 0;
    while head < n && head < m && old[head] == new[head] {
        head += 1;
    }
    let mut tail = 0;
    while tail < n - head && tail < m - head && old[n - 1 - tail] == new[m - 1 - tail] {
        tail += 1;
    }
    let a = &old[head..n - tail];
    let b = &new[head..m - tail];
    let mut ops: Vec<Op> = (0..head).map(|i| Op::Equal(i, i)).collect();
    if a.len().saturating_mul(b.len()) > MAX_CELLS {
        ops.extend((0..a.len()).map(|i| Op::Delete(head + i)));
        ops.extend((0..b.len()).map(|j| Op::Insert(head + j)));
    } else {
        // lcs[i * width + j]: length of the LCS of a[i..] and b[j..].
        let width = b.len() + 1;
        let mut lcs = vec![0u32; (a.len() + 1) * width];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                lcs[i * width + j] = if a[i] == b[j] {
                    lcs[(i + 1) * width + j + 1] + 1
                } else {
                    lcs[(i + 1) * width + j].max(lcs[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < a.len() && j < b.len() {
            if a[i] == b[j] {
                ops.push(Op::Equal(head + i, head + j));
                i += 1;
                j += 1;
            } else if lcs[(i + 1) * width + j] >= lcs[i * width + j + 1] {
                ops.push(Op::Delete(head + i));
                i += 1;
            } else {
                ops.push(Op::Insert(head + j));
                j += 1;
            }
        }
        ops.extend((i..a.len()).map(|i| Op::Delete(head + i)));
        ops.extend((j..b.len()).map(|j| Op::Insert(head + j)));
    }
    ops.extend((0..tail).map(|k| Op::Equal(n - tail + k, m - tail + k)));
    ops
}

/// The hunks that turn `old` into `new`, each with up to `context`
/// unchanged lines around its changes. Equal texts give no hunks.
pub fn line_diff(old: &str, new: &str, context: usize) -> Vec<DiffHunk> {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let ops = edit_script(&old_lines, &new_lines);
    // Lines of each side before op `k`.
    let mut old_before = Vec::with_capacity(ops.len() + 1);
    let mut new_before = Vec::with_capacity(ops.len() + 1);
    let (mut o, mut n) = (0usize, 0usize);
    for op in &ops {
        old_before.push(o);
        new_before.push(n);
        match op {
            Op::Equal(..) => {
                o += 1;
                n += 1;
            }
            Op::Delete(_) => o += 1,
            Op::Insert(_) => n += 1,
        }
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for (k, op) in ops.iter().enumerate() {
        if matches!(op, Op::Equal(..)) {
            continue;
        }
        let start = k.saturating_sub(context);
        let end = (k + context).min(ops.len() - 1);
        match ranges.last_mut() {
            Some(last) if start <= last.1 + 1 => last.1 = last.1.max(end),
            _ => ranges.push((start, end)),
        }
    }
    ranges
        .into_iter()
        .map(|(start, end)| {
            let mut lines = Vec::new();
            let (mut old_count, mut new_count) = (0, 0);
            for op in &ops[start..=end] {
                let (kind, text) = match *op {
                    Op::Equal(i, _) => {
                        old_count += 1;
                        new_count += 1;
                        (DiffLineKind::Context, old_lines[i])
                    }
                    Op::Delete(i) => {
                        old_count += 1;
                        (DiffLineKind::Removed, old_lines[i])
                    }
                    Op::Insert(j) => {
                        new_count += 1;
                        (DiffLineKind::Added, new_lines[j])
                    }
                };
                lines.push(DiffLine {
                    kind,
                    text: text.to_owned(),
                });
            }
            DiffHunk {
                old_start: old_before[start] + usize::from(old_count > 0),
                old_lines: old_count,
                new_start: new_before[start] + usize::from(new_count > 0),
                new_lines: new_count,
                lines,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_texts_have_no_hunks() {
        assert!(line_diff("a\nb\n", "a\nb\n", 3).is_empty());
        assert!(line_diff("", "", 3).is_empty());
    }

    #[test]
    fn changes_come_with_context() {
        let old = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
        let new = "1\n2\n3\n4\nfive\n6\n7\n8\n9\n";
        let hunks = line_diff(old, new, 3);
        assert_eq!(hunks.len(), 1);
        let hunk = &hunks[0];
        assert_eq!(
            (
                hunk.old_start,
                hunk.old_lines,
                hunk.new_start,
                hunk.new_lines
            ),
            (2, 7, 2, 7)
        );
        let marks: String = hunk
            .lines
            .iter()
            .map(|l| match l.kind {
                DiffLineKind::Context => ' ',
                DiffLineKind::Added => '+',
                DiffLineKind::Removed => '-',
            })
            .collect();
        assert_eq!(marks, "   -+   ");
        let file = FileDiff {
            file: "hz-server.env".into(),
            change: FileChange::Modified,
            hunks,
        };
        let text = file.to_unified();
        assert!(text.starts_with("--- a/hz-server.env\n+++ b/hz-server.env\n@@ -2,7 +2,7 @@\n"));
        assert!(text.contains("\n-5\n+five\n"));
    }

    #[test]
    fn distant_changes_make_separate_hunks_and_empty_sides_count_from_zero() {
        let old: String = (1..=20).map(|i| format!("{i}\n")).collect();
        let new: String = (1..=20)
            .map(|i| match i {
                2 => "two\n".to_owned(),
                19 => "nineteen\n".to_owned(),
                other => format!("{other}\n"),
            })
            .collect();
        assert_eq!(line_diff(&old, &new, 3).len(), 2);
        let added = line_diff("", "a\nb\n", 3);
        assert_eq!(
            (
                added[0].old_start,
                added[0].old_lines,
                added[0].new_start,
                added[0].new_lines
            ),
            (0, 0, 1, 2)
        );
        let removed = line_diff("a\n", "", 3);
        assert_eq!(
            (
                removed[0].old_start,
                removed[0].old_lines,
                removed[0].new_start,
                removed[0].new_lines
            ),
            (1, 1, 0, 0)
        );
    }
}

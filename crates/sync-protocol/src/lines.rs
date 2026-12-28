//! Files of lines which are joined without losing a line: Kakiume's learning
//! ([`crate::app_settings::JOURNALS`]), to which lines are only appended, each with an id of its own, and its registered
//! words ([`crate::app_settings::is_merged`]), which are edited.
//!
//! Lines are compared without their line ending. Empty lines say nothing.

use std::collections::HashSet;

use crate::hash;

fn lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|&byte| byte == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .filter(|line| !line.is_empty())
}

fn set(bytes: &[u8]) -> HashSet<&[u8]> {
    lines(bytes).collect()
}

/// The bytes of `bytes` up to the end of its last whole line. What follows is still being written.
pub fn whole(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().rposition(|&byte| byte == b'\n');
    &bytes[..end.map_or(0, |at| at + 1)]
}

/// The hash of the line which `bytes` ends with (they end in a newline); empty for none. Lines of a journal are all
/// different, so it tells what was read up to there.
pub fn last_line_hash(bytes: &[u8]) -> String {
    let Some(body) = bytes.strip_suffix(b"\n") else {
        return String::new();
    };
    let start = body
        .iter()
        .rposition(|&byte| byte == b'\n')
        .map_or(0, |at| at + 1);
    hash::hash_bytes(&body[start..])
}

/// From where a journal is answered to one who had read it up to `from`, where the line `last` ended: `from`, or 0
/// when the journal does not hold that there (it went back to an older copy).
pub fn resume(journal: &[u8], from: u64, last: &str) -> u64 {
    let held = usize::try_from(from)
        .ok()
        .and_then(|end| journal.get(..end))
        .is_some_and(|read| read.is_empty() || last_line_hash(read) == last);
    if held {
        from
    } else {
        0
    }
}

/// The first whole lines of `lines` which fit in `limit` bytes (the first one whatever its length), and the rest.
pub fn part(lines: &[u8], limit: usize) -> (&[u8], &[u8]) {
    if lines.len() <= limit {
        return (lines, &[]);
    }
    let newline = |&byte: &u8| byte == b'\n';
    let end = lines[..limit]
        .iter()
        .rposition(newline)
        .or_else(|| lines.iter().position(newline))
        .map_or(lines.len(), |at| at + 1);
    lines.split_at(end)
}

/// The whole lines of `from` which `to` does not have, each once, in their order, each ending in a newline.
pub fn missing<'a>(to: &'a [u8], from: &'a [u8]) -> Vec<u8> {
    let mut had = set(whole(to));
    let mut added = Vec::new();
    for line in lines(whole(from)) {
        if had.insert(line) {
            added.extend_from_slice(line);
            added.push(b'\n');
        }
    }
    added
}

/// What to append to a journal `to` so that it has every line of `from`; empty when it has. It starts a new line when
/// `to` ends within one.
pub fn appended(to: &[u8], from: &[u8]) -> Vec<u8> {
    let mut added = missing(to, from);
    if !added.is_empty() && !to.is_empty() && !to.ends_with(b"\n") {
        added.insert(0, b'\n');
    }
    added
}

/// Two contents which were changed from `base`, merged: a line which either side removed is removed, one which either
/// added is there. `theirs` keeps its order, and what `ours` added follows.
pub fn three_way<'a>(base: &'a [u8], theirs: &'a [u8], ours: &'a [u8]) -> Vec<u8> {
    let (before, mine) = (set(base), set(ours));
    let mut had = set(theirs);
    let kept = lines(theirs).filter(|line| mine.contains(line) || !before.contains(line));
    let mut merged = Vec::new();
    let mut push = |line: &[u8]| {
        merged.extend_from_slice(line);
        merged.push(b'\n');
    };
    kept.for_each(&mut push);
    for line in lines(ours) {
        if !before.contains(line) && had.insert(line) {
            push(line);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joining_keeps_every_line_of_both() {
        assert_eq!(missing(b"# h\na\nb\n", b"# h\r\nb\r\nc\nc\nd\n"), b"c\nd\n");
        assert_eq!(missing(b"a\n", b"a\n"), b"");
        // a line which is still being written is neither had nor taken
        assert_eq!(missing(b"a\nb", b"b\nc"), b"b\n");
        assert_eq!(appended(b"a\n", b"a\nb\n"), b"b\n");
        assert_eq!(appended(b"a\npart", b"b\n"), b"\nb\n");
        assert_eq!(appended(b"a\npart", b"a\n"), b"");
        assert_eq!(appended(b"", b"# h\na\n"), b"# h\na\n");
        assert_eq!(whole(b"a\nb"), b"a\n");
        assert_eq!(whole(b"ab"), b"");
    }

    #[test]
    fn a_journal_is_read_on_from_where_it_was_left() {
        let journal = b"a\nbb\nc\n";
        let at = |end: usize| last_line_hash(&journal[..end]);
        assert_eq!(resume(journal, 0, ""), 0);
        assert_eq!(resume(journal, 5, &at(5)), 5);
        assert_eq!(resume(journal, 7, &at(7)), 7);
        // another line there, shorter than what was read, or within a line
        assert_eq!(resume(b"a\nxx\nc\n", 5, &at(5)), 0);
        assert_eq!(resume(b"a\n", 5, &at(5)), 0);
        assert_eq!(resume(journal, 4, &at(5)), 0);
        assert_eq!(part(journal, 100), (&journal[..], &b""[..]));
        assert_eq!(part(journal, 4), (&b"a\n"[..], &b"bb\nc\n"[..]));
        assert_eq!(
            part(b"long line\nc\n", 3),
            (&b"long line\n"[..], &b"c\n"[..])
        );
    }

    #[test]
    fn a_removed_line_does_not_come_back() {
        let base = b"# h\nfoo\nbar\n";
        // one side removed foo, the other added baz
        assert_eq!(
            three_way(base, b"# h\nbar\n", b"# h\nfoo\nbar\nbaz\n"),
            b"# h\nbar\nbaz\n"
        );
        assert_eq!(
            three_way(base, b"# h\nfoo\nbar\nbaz\n", b"# h\nbar\n"),
            b"# h\nbar\nbaz\n"
        );
        // both added the same, one edited a line
        assert_eq!(
            three_way(
                base,
                b"# h\nfoo!\nbar\nnew\n",
                b"# h\r\nfoo\r\nbar\r\nnew\r\n"
            ),
            b"# h\nfoo!\nbar\nnew\n"
        );
        // both removed
        assert_eq!(three_way(base, b"# h\n", b"# h\n"), b"# h\n");
    }
}

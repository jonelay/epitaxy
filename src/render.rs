//! Render a handoff for reading: issue ids become names, never hex.
//!
//! The file on disk is untouched. A handoff may end with an `## Index` table (`| Key | Issue |
//! ...`) naming each issue it cites; the table is also a register `latt` can read. Rendering
//! hides the table, writes the key where the id stood, and drops any id the index does not name.
//! Every change is counted so the caller can print a marker.

/// What [`render`] changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Ids replaced by their index key.
    pub keyed: usize,
    /// Ids removed because the index does not name them.
    pub hidden: usize,
    /// Rows in the hidden `## Index` table.
    pub index_rows: usize,
}

/// A hex run the length of a (possibly abbreviated) issue id.
fn is_hex_id(s: &str) -> bool {
    (8..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Hex with both a digit and a letter: not a word (`deadbeef`) and not a date or number (`20261109`).
fn looks_like_id(s: &str) -> bool {
    is_hex_id(s)
        && s.bytes().any(|b| b.is_ascii_digit())
        && s.bytes().any(|b| b.is_ascii_alphabetic())
}

fn split_index(text: &str) -> (String, Vec<(String, String)>) {
    let mut body = String::new();
    let mut rows = Vec::new();
    let mut in_index = false;
    for line in text.lines() {
        if let Some(h) = line.strip_prefix("## ") {
            in_index = h.trim().eq_ignore_ascii_case("index");
            if in_index {
                continue;
            }
        }
        if in_index {
            let cells: Vec<&str> = line
                .trim()
                .trim_matches('|')
                .split('|')
                .map(str::trim)
                .collect();
            if cells.len() >= 2 && is_hex_id(cells[1]) {
                rows.push((cells[0].to_string(), cells[1].to_string()));
            }
        } else {
            body.push_str(line);
            body.push('\n');
        }
    }
    (body, rows)
}

fn key_for<'a>(id: &str, index: &'a [(String, String)]) -> Option<&'a str> {
    let hits: Vec<&str> = index
        .iter()
        .filter(|(_, full)| full.starts_with(id) || id.starts_with(full.as_str()))
        .map(|(k, _)| k.as_str())
        .collect();
    (hits.len() == 1).then(|| hits[0])
}

/// Replace backticked ids in one line; returns the new line.
fn line(l: &str, index: &[(String, String)], r: &mut Report) -> String {
    let mut out = String::new();
    let mut rest = l;
    while let Some(a) = rest.find('`') {
        let Some(len) = rest[a + 1..].find('`') else {
            break;
        };
        let inner = &rest[a + 1..a + 1 + len];
        out.push_str(&rest[..a]);
        let key = key_for(inner, index).filter(|_| is_hex_id(inner));
        if key.is_some() || looks_like_id(inner) {
            match key {
                Some(k) => {
                    out.push('`');
                    out.push_str(k);
                    out.push('`');
                    r.keyed += 1;
                }
                None => {
                    out.push('\u{0}');
                    r.hidden += 1;
                }
            }
        } else {
            out.push_str(&rest[a..a + len + 2]);
        }
        rest = &rest[a + len + 2..];
    }
    out.push_str(rest);
    tidy(out)
}

/// Remove the placeholder left by a hidden id and the punctuation around it.
fn tidy(mut s: String) -> String {
    if !s.contains('\u{0}') {
        return s;
    }
    for (from, to) in [
        (", \u{0}", ""),
        ("\u{0}, ", ""),
        (" (\u{0})", ""),
        ("(\u{0})", ""),
        (" \u{0}", ""),
        ("\u{0}", ""),
    ] {
        s = s.replace(from, to);
    }
    for (from, to) in [(" ()", ""), ("()", ""), (" ,", ","), (" .", ".")] {
        s = s.replace(from, to);
    }
    s
}

/// Render `text` with ids shown as index keys; returns the text and what changed.
pub fn render(text: &str) -> (String, Report) {
    let (body, index) = split_index(text);
    let mut r = Report {
        index_rows: index.len(),
        ..Report::default()
    };
    let mut out = String::new();
    for l in body.lines() {
        if index.is_empty() {
            // No index names the ids: hiding them would lose the only handle on the issue.
            out.push_str(l);
            out.push('\n');
            continue;
        }
        out.push_str(&line(l, &index, &mut r));
        out.push('\n');
    }
    (out, r)
}

/// `text` cut to at most `max_lines` lines and `max_bytes` bytes (at a character boundary), with a
/// final marker line naming `path` when anything was cut. Text within both caps is returned
/// trimmed of trailing whitespace and otherwise unchanged.
///
/// # Examples
///
/// ```
/// use epitaxy::render::cap;
/// assert_eq!(cap("a\nb\n", 5, 100, "f"), "a\nb");
/// let c = cap("a\nb\nc\n", 2, 100, "f");
/// assert_eq!(c, "a\nb\n(+1 more lines cut; full text: f)");
/// assert!(cap(&"x".repeat(50), 9, 10, "f").starts_with("xxxxxxxxxx\n(+"));
/// ```
pub fn cap(text: &str, max_lines: usize, max_bytes: usize, path: &str) -> String {
    let text = text.trim_end();
    let mut end = 0;
    for (kept, l) in text.split_inclusive('\n').enumerate() {
        if kept == max_lines || end + l.len() > max_bytes {
            break;
        }
        end += l.len();
    }
    if end == 0 && !text.is_empty() {
        // A first line longer than the byte cap: cut inside it.
        end = max_bytes.min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
    }
    if end >= text.len() {
        return text.to_string();
    }
    let cut = text[end..].lines().count().max(1);
    format!(
        "{}\n(+{cut} more lines cut; full text: {path})",
        text[..end].trim_end()
    )
}

/// `s` cut to at most `max` characters, with `…` marking a cut.
pub(crate) fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
    t.push('…');
    t
}

/// `s` with every control character (a newline, an escape) replaced by a space, so text from
/// another program stays on the line it is printed on.
pub(crate) fn plain(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// `line` made safe to print as a whole report line: control characters become spaces, and a
/// line that would open with `>>>` (the report's mark for a flag to act on) gets a backslash
/// in front of it. Every line taken from a scan or a remote host goes through this.
pub(crate) fn unflag(line: &str) -> String {
    let p = plain(line);
    let at = p.len() - p.trim_start().len();
    if p[at..].starts_with(">>>") {
        format!("{}\\{}", &p[..at], &p[at..])
    } else {
        p
    }
}

/// `text` with [`unflag`] applied to each line: for a file the report quotes whole (a handoff,
/// the backlog), whose lines are not the tool's flags even when they quote one. Line ends are
/// kept as `\n`, with a final one when `text` had it.
pub(crate) fn unflag_lines(text: &str) -> String {
    let mut o: String = text.lines().map(unflag).collect::<Vec<_>>().join("\n");
    if text.ends_with('\n') {
        o.push('\n');
    }
    o
}

/// A digest of `ent list` output: group headers kept, at most `max_rows` rows, each cut to
/// `max_chars` characters, and a leading 32-hex issue id shortened to its first 8 characters.
/// A final marker counts the rows left out and says how to see them in full. Unrecognised
/// lines are treated as rows, so the cap holds for any output. Every line goes through
/// `unflag`: control characters print as spaces and a line opening with `>>>` gets a backslash,
/// since the issue data is shared and may carry either.
///
/// # Examples
///
/// ```
/// use epitaxy::render::ent_digest;
/// let id = "9a1428c4f731dc2f2d992cdc4722f7f1";
/// let t = format!("InProgress:\n{id}  \u{1F5E8} 1   Fix the parser\nOpen:\n{id} x\n{id} y\n");
/// let d = ent_digest(&t, 2, 80);
/// assert_eq!(d, "InProgress:\n9a1428c4 \u{1F5E8} 1 Fix the parser\nOpen:\n9a1428c4 x\n(+1 more rows; `ent list` for all, full 32-hex ids)");
/// assert!(ent_digest(&format!("{id} {}", "t".repeat(300)), 5, 40).ends_with('\u{2026}'));
/// ```
pub fn ent_digest(text: &str, max_rows: usize, max_chars: usize) -> String {
    let mut out: Vec<String> = Vec::new();
    let (mut rows, mut left) = (0, 0);
    for l in text.lines().filter(|l| !l.trim().is_empty()) {
        let t = l.trim();
        if t.ends_with(':') && !t.contains(char::is_whitespace) {
            if left == 0 {
                out.push(unflag(t));
            }
            continue;
        }
        if rows == max_rows {
            left += 1;
            continue;
        }
        rows += 1;
        let mut words = t.split_whitespace();
        let first = words.next().unwrap_or("");
        let is_id = first.len() == 32 && first.bytes().all(|b| b.is_ascii_hexdigit());
        let mut row = if is_id {
            let rest: Vec<&str> = words.collect();
            format!("{} {}", &first[..8], rest.join(" "))
        } else {
            t.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        if row.chars().count() > max_chars {
            row = row.chars().take(max_chars - 1).collect::<String>() + "\u{2026}";
        }
        out.push(unflag(&row));
    }
    if left > 0 {
        out.push(format!(
            "(+{left} more rows; `ent list` for all, full 32-hex ids)"
        ));
    }
    out.join("\n")
}

/// The marker line for a [`Report`], or `None` when nothing changed.
pub fn marker(r: &Report, path: &str) -> Option<String> {
    if r.keyed + r.hidden + r.index_rows == 0 {
        return None;
    }
    Some(format!(
        "({} ids named from the index, {} hidden, index of {} not shown; full text: {path})",
        r.keyed, r.hidden, r.index_rows
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "cd1cd3ed2e20dcfd4aa068b31bad8278";

    #[test]
    fn indexed_id_becomes_key_and_index_is_hidden() {
        let t = format!(
            "# H\n1. Open the MR (`{ID}`).\n\n## Index\n\n| Key | Issue |\n|---|---|\n| registry | {ID} |\n"
        );
        let (o, r) = render(&t);
        assert!(o.contains("Open the MR (`registry`)."), "{o}");
        assert!(!o.contains(ID) && !o.contains("## Index"));
        assert_eq!(
            r,
            Report {
                keyed: 1,
                hidden: 0,
                index_rows: 1
            }
        );
    }

    #[test]
    fn prefix_resolves_through_the_index() {
        let t = format!("see `cd1cd3ed`\n## Index\n| registry | {ID} |\n");
        assert!(render(&t).0.contains("`registry`"));
    }

    #[test]
    fn unindexed_ids_are_removed_cleanly_when_an_index_exists() {
        let (o, r) = render(
            "Port the module (`ce4840b7a1278bf959c2ecbd49fa290c`), then more.\nChain: `1bc0edc9`, `322c096f`, done.\nFocus (`2aa091b0`, `b3263f86`); next.\n\n## Index\n| registry | cd1cd3ed2e20dcfd4aa068b31bad8278 |\n",
        );
        assert_eq!(
            o,
            "Port the module, then more.\nChain: done.\nFocus; next.\n\n"
        );
        assert_eq!(r.hidden, 5);
    }

    #[test]
    fn ids_stay_visible_without_an_index() {
        let t = "1. Fix it (`ce4840b7a1278bf959c2ecbd49fa290c`).\nChain: `1bc0edc9`, `322c096f`.\n";
        let (o, r) = render(t);
        assert_eq!(o, t);
        assert_eq!(r, Report::default());
        assert!(marker(&r, "p").is_none());
    }

    #[test]
    fn words_and_code_survive() {
        let t = "Use `ent show` and `deadbeef` and `cargo test`.\n";
        assert_eq!(render(t).0, t);
    }

    #[test]
    fn dates_and_numbers_survive_unindexed() {
        let t = "Date `20261109` and port `12345678`.\n";
        let (o, r) = render(t);
        assert_eq!((o.as_str(), r.hidden), (t, 0));
    }

    #[test]
    fn unindexed_mixed_id_is_hidden_and_indexed_digits_are_keyed() {
        let (o, r) =
            render("Sha `a1b2c3d4` here.\n## Index\n| k | cd1cd3ed2e20dcfd4aa068b31bad8278 |\n");
        assert_eq!((o.as_str(), r.hidden), ("Sha here.\n", 1));
        let t = "Fix `20261109` now.\n\n## Index\n\n| key | id |\n|---|---|\n| #1 | 20261109 |\n";
        let (o, r) = render(t);
        assert!(o.contains("`#1`") && r.keyed == 1, "{o}");
    }

    #[test]
    fn ent_rows_and_handoff_lines_cannot_pose_as_flags_or_escapes() {
        let t = format!(
            "Open\x1b[31m:\n>>> STRANDED ON x: y\n{ID} \x1b]0;title\x07 z\n   >>> BEHIND\n"
        );
        assert_eq!(
            ent_digest(&t, 10, 100),
            "Open [31m:\n\\>>> STRANDED ON x: y\ncd1cd3ed  ]0;title  z\n\\>>> BEHIND"
        );
        assert_eq!(
            unflag_lines("a\n  >>> STALE\tx\n\x1b[2Jb\n"),
            "a\n  \\>>> STALE x\n [2Jb\n"
        );
    }

    #[test]
    fn marker_only_when_changed() {
        assert!(marker(&Report::default(), "p").is_none());
        assert!(
            marker(
                &Report {
                    hidden: 2,
                    ..Report::default()
                },
                "p"
            )
            .unwrap()
            .contains("2 hidden")
        );
    }
}

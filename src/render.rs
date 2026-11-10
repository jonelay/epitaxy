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
        out.push_str(&line(l, &index, &mut r));
        out.push('\n');
    }
    (out, r)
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
    fn unindexed_ids_are_removed_cleanly() {
        let (o, r) = render(
            "Port the module (`ce4840b7a1278bf959c2ecbd49fa290c`), then more.\nChain: `1bc0edc9`, `322c096f`, done.\nFocus (`2aa091b0`, `b3263f86`); next.\n",
        );
        assert_eq!(
            o,
            "Port the module, then more.\nChain: done.\nFocus; next.\n"
        );
        assert_eq!(r.hidden, 5);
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
        let (o, r) = render("Sha `a1b2c3d4` here.\n");
        assert_eq!((o.as_str(), r.hidden), ("Sha here.\n", 1));
        let t = "Fix `20261109` now.\n\n## Index\n\n| key | id |\n|---|---|\n| #1 | 20261109 |\n";
        let (o, r) = render(t);
        assert!(o.contains("`#1`") && r.keyed == 1, "{o}");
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

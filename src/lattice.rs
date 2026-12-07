//! The optional Lattice scan: `latt validate` runs named by a tracked file, reduced to counts.

use crate::render::{plain, unflag};
use crate::{End, Keep, Repo, SD};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::time::Duration;

/// The scan list, relative to the repository root: one `latt validate` argument line per scan.
pub const SCAN_FILE: &str = "notes/sessions/latt-scan";
/// Most scans run from one file.
const MAX_SCANS: usize = 4;
/// Most error findings printed per scan.
const MAX_FINDINGS: usize = 5;
/// Most severities counted by name besides error, warning, info and hint.
const MAX_OTHER: usize = 4;
/// Seconds one scan may take.
const SCAN_SECS: u64 = 60;
/// Seconds all the scans of one section may take together. Both subcommands wait for the section,
/// `epitaxy start` possibly as a hook on every session start, so four slow scans must not add
/// up to four full limits; scans the budget leaves no time for are reported as not run.
const BUDGET_SECS: u64 = 120;
/// Bytes of one scan's stdout that are read; longer output is reported as unreadable.
const SCAN_BYTES: usize = 1024 * 1024;
/// Deepest nesting the reader follows: deeper output is unreadable, not a stack overflow.
const MAX_DEPTH: usize = 64;

/// The scans a `latt-scan` file names: one per line, split on blanks, `#` comments and blank
/// lines skipped. No shell reads the line, so quotes and globs are literal.
///
/// # Examples
///
/// ```
/// use epitaxy::lattice::scans;
/// let s = scans("# registers\n--profile p.yaml --target .\n\n");
/// assert_eq!(s, [["--profile", "p.yaml", "--target", "."]]);
/// ```
pub fn scans(text: &str) -> Vec<Vec<String>> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.split_whitespace().map(String::from).collect())
        .collect()
}

/// Whether `c` is JSON whitespace: space, tab, line feed or carriage return, and no other
/// blank (a form feed is not one).
fn blank(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r')
}

/// Whether `t` is a JSON number: an optional minus, an integer part with no leading zero, an
/// optional fraction, an optional exponent; every part that is present has a digit.
fn is_number(t: &[u8]) -> bool {
    let digits = |t: &[u8]| t.iter().take_while(|c| c.is_ascii_digit()).count();
    let mut t = t.strip_prefix(b"-").unwrap_or(t);
    let n = digits(t);
    if n == 0 || (n > 1 && t[0] == b'0') {
        return false;
    }
    t = &t[n..];
    if let Some(frac) = t.strip_prefix(b".") {
        let n = digits(frac);
        if n == 0 {
            return false;
        }
        t = &frac[n..];
    }
    if let [b'e' | b'E', exp @ ..] = t {
        let exp = match exp {
            [b'+' | b'-', rest @ ..] => rest,
            all => all,
        };
        return !exp.is_empty() && digits(exp) == exp.len();
    }
    t.is_empty()
}

/// A cursor over JSON text. It reads by the JSON grammar, so a reshaped, cut or malformed
/// document is an error, and keeps only what [`findings`] asks for. Each byte is passed once
/// and nesting is followed to [`MAX_DEPTH`], so time is linear and the stack bounded.
struct Cur<'a> {
    b: &'a [u8],
    i: usize,
}

impl Cur<'_> {
    /// The next byte after any whitespace, not consumed.
    fn peek(&mut self) -> Option<u8> {
        while self.b.get(self.i).is_some_and(|c| blank(*c)) {
            self.i += 1;
        }
        self.b.get(self.i).copied()
    }

    /// Consume `c`, which must come next.
    fn eat(&mut self, c: u8) -> Result<(), String> {
        if self.peek() == Some(c) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("expected `{}` at byte {}", c as char, self.i))
        }
    }

    /// The four hex digits at `at` as a number; a sign or a short run is not one.
    fn hex4(&self, at: usize) -> Option<u32> {
        self.b
            .get(at..at + 4)?
            .iter()
            .try_fold(0u32, |n, c| Some(n * 16 + (*c as char).to_digit(16)?))
    }

    /// Read one string, decoding its escapes: `\uXXXX` with surrogate pairs (a lone surrogate
    /// is U+FFFD), and `\b \f \n \r \t` as the control characters they name. A control
    /// character below U+0020 that is not escaped is an error, as JSON has it.
    fn string(&mut self) -> Result<String, String> {
        self.eat(b'"')?;
        let mut out = Vec::new();
        loop {
            let c = *self.b.get(self.i).ok_or("unterminated string")?;
            self.i += 1;
            match c {
                b'"' => return Ok(String::from_utf8_lossy(&out).into_owned()),
                b'\\' => {
                    let e = *self.b.get(self.i).ok_or("unterminated string")?;
                    self.i += 1;
                    let ch = match e {
                        b'"' | b'\\' | b'/' => e as char,
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hi = self.hex4(self.i).ok_or("bad \\u escape")?;
                            self.i += 4;
                            let lo = (self.b.get(self.i..self.i + 2) == Some(&b"\\u"[..]))
                                .then(|| self.hex4(self.i + 2))
                                .flatten();
                            match (hi, lo) {
                                (0xD800..=0xDBFF, Some(lo @ 0xDC00..=0xDFFF)) => {
                                    self.i += 6;
                                    char::from_u32(0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00))
                                        .unwrap_or('\u{fffd}')
                                }
                                _ => char::from_u32(hi).unwrap_or('\u{fffd}'),
                            }
                        }
                        _ => return Err("bad escape in a string".into()),
                    };
                    out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
                }
                0..0x20 => {
                    return Err(format!(
                        "raw control character in a string at byte {}",
                        self.i - 1
                    ));
                }
                c => out.push(c),
            }
        }
    }

    /// Read a number, `true`, `false` or `null`, as written.
    fn scalar(&mut self) -> Result<String, String> {
        self.peek();
        let end = self.b[self.i..]
            .iter()
            .position(|c| matches!(c, b',' | b'}' | b']') || blank(*c))
            .map_or(self.b.len(), |n| self.i + n);
        let t = &self.b[self.i..end];
        if !(is_number(t) || matches!(t, b"true" | b"false" | b"null")) {
            return Err(format!("unexpected text at byte {}", self.i));
        }
        self.i = end;
        Ok(String::from_utf8_lossy(t).into_owned())
    }

    /// Read the object or array that opens at the cursor through its `close`, calling `one`
    /// at the start of each member.
    fn members(
        &mut self,
        close: u8,
        mut one: impl FnMut(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        self.i += 1; // The opening bracket, which the caller has seen.
        if self.peek() == Some(close) {
            self.i += 1;
            return Ok(());
        }
        loop {
            one(self)?;
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(c) if c == close => {
                    self.i += 1;
                    return Ok(());
                }
                _ => {
                    return Err(format!(
                        "expected `,` or `{}` at byte {}",
                        close as char, self.i
                    ));
                }
            }
        }
    }

    /// Read past one value of any kind.
    fn skip(&mut self, depth: usize) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err("nested too deeply".into());
        }
        match self.peek() {
            Some(b'"') => self.string().map(drop),
            Some(b'{') => self.members(b'}', |c| {
                c.string()?;
                c.eat(b':')?;
                c.skip(depth + 1)
            }),
            Some(b'[') => self.members(b']', |c| c.skip(depth + 1)),
            Some(_) => self.scalar().map(drop),
            None => Err("ends early".into()),
        }
    }
}

/// The objects of the top-level `findings` array in `latt validate --format json` output, each
/// as key to value text (strings decoded; numbers and `null` as written; nested values left
/// out).
///
/// # Errors
/// The text is not one JSON object with a `findings` key holding an array of objects. A
/// failed, cut or reshaped scan must not read as a clean one, so nothing is guessed.
///
/// # Examples
///
/// ```
/// use epitaxy::lattice::findings;
/// let f = findings(r#"{"findings": [{"code": "X", "line": 3, "severity": "error"}], "scope": {}}"#)
///     .unwrap();
/// assert_eq!(f.len(), 1);
/// assert_eq!((f[0]["code"].as_str(), f[0]["line"].as_str()), ("X", "3"));
/// assert!(findings("not json").is_err());
/// assert!(findings(r#"{"result": {"findings": []}}"#).is_err());
/// ```
pub fn findings(json: &str) -> Result<Vec<BTreeMap<String, String>>, String> {
    let mut c = Cur {
        b: json.as_bytes(),
        i: 0,
    };
    match c.peek() {
        Some(b'{') => {}
        None => return Err("empty".into()),
        Some(_) => return Err("not a JSON object".into()),
    }
    let mut found: Option<Vec<BTreeMap<String, String>>> = None;
    c.members(b'}', |c| {
        let key = c.string()?;
        c.eat(b':')?;
        if key != "findings" {
            return c.skip(1);
        }
        if found.is_some() {
            return Err("more than one `findings` key".into());
        }
        if c.peek() != Some(b'[') {
            return Err("`findings` is not an array".into());
        }
        let mut list = Vec::new();
        c.members(b']', |c| {
            if c.peek() != Some(b'{') {
                return Err("a finding is not an object".into());
            }
            let mut f = BTreeMap::new();
            c.members(b'}', |c| {
                let k = c.string()?;
                c.eat(b':')?;
                match c.peek() {
                    Some(b'"') => {
                        f.insert(k, c.string()?);
                    }
                    Some(b'{' | b'[') => c.skip(3)?,
                    _ => {
                        f.insert(k, c.scalar()?);
                    }
                }
                Ok(())
            })?;
            list.push(f);
            Ok(())
        })?;
        found = Some(list);
        Ok(())
    })?;
    if c.peek().is_some() {
        return Err("text after the JSON object".into());
    }
    found.ok_or_else(|| "no top-level `findings` array".to_string())
}

/// One scan's result lines: the counts by severity, then the first error findings. Severity
/// is compared without regard to case. Output [`findings`] cannot read gives one line that
/// says so, with the start of the text; it never reads as "no findings".
///
/// # Examples
///
/// ```
/// use epitaxy::lattice::digest;
/// let json = r#"{"findings": [
///   {"code": "VACANCY", "file": "a.md", "line": 3, "message": "no such node", "severity": "error"},
///   {"code": "COVERAGE", "file": "b.md", "line": 9, "message": "untested", "severity": "hint"}]}"#;
/// assert_eq!(
///     digest(json, Some(1)),
///     "exit 1: 1 error, 1 hint\n  VACANCY a.md:3 no such node"
/// );
/// assert_eq!(digest("{\"findings\": []}", Some(0)), "exit 0: no findings");
/// assert_eq!(
///     digest("Error: no profile", Some(0)),
///     "exit 0: unreadable latt output (not a JSON object): Error: no profile"
/// );
/// ```
pub fn digest(json: &str, code: Option<i32>) -> String {
    let exit = code.map_or("?".to_string(), |c| c.to_string());
    let all = match findings(json) {
        Ok(all) => all,
        Err(why) => {
            let start: String = json.trim().chars().take(80).collect();
            let mut o = format!("exit {exit}: unreadable latt output ({why})");
            if !start.is_empty() {
                let _ = write!(o, ": {}", plain(&start));
            }
            return o;
        }
    };
    let severity = |f: &BTreeMap<String, String>| {
        let s = f.get("severity").map_or("unknown", |s| s.trim());
        plain(&crate::render::clip(&s.to_lowercase(), 20))
    };
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for f in &all {
        *counts.entry(severity(f)).or_default() += 1;
    }
    // Most severe first; anything else follows in name order, the first few by name.
    let mut parts = Vec::new();
    for sev in ["error", "warning", "info", "hint"] {
        if let Some(n) = counts.remove(sev) {
            parts.push(format!("{n} {sev}{}", if n == 1 { "" } else { "s" }));
        }
    }
    parts.extend(
        counts
            .iter()
            .take(MAX_OTHER)
            .map(|(s, n)| format!("{n} {s}")),
    );
    if counts.len() > MAX_OTHER {
        let rest: usize = counts.values().skip(MAX_OTHER).sum();
        parts.push(format!(
            "{rest} of {} other severities",
            counts.len() - MAX_OTHER
        ));
    }
    let mut o = format!(
        "exit {exit}: {}",
        if parts.is_empty() {
            "no findings".to_string()
        } else {
            parts.join(", ")
        }
    );
    let get = |f: &BTreeMap<String, String>, k: &str| f.get(k).cloned().unwrap_or_default();
    let errors: Vec<_> = all.iter().filter(|f| severity(f) == "error").collect();
    for f in errors.iter().take(MAX_FINDINGS) {
        let line = format!(
            "{} {}:{} {}",
            get(f, "code"),
            get(f, "file"),
            get(f, "line"),
            get(f, "message")
        );
        let _ = write!(
            o,
            "\n{}",
            unflag(&format!("  {}", crate::render::clip(&line, 200)))
        );
    }
    if errors.len() > MAX_FINDINGS {
        let _ = write!(o, "\n  (+{} more errors)", errors.len() - MAX_FINDINGS);
    }
    o
}

/// A duration in seconds for a message: whole when it is, else to one decimal.
fn secs(d: Duration) -> String {
    if d.subsec_millis() == 0 {
        d.as_secs().to_string()
    } else {
        format!("{:.1}", d.as_secs_f64())
    }
}

/// The `## LATTICE` section body, or `None` when the repository has no `latt-scan` file or it
/// names no scan. Each scan runs `latt validate <line> --format json` in the repository root,
/// for at most 60 s; the scans of one section share a budget of 120 s.
pub fn section(repo: &Repo) -> Option<String> {
    let text = crate::read_lossy(repo.path(SCAN_FILE)).ok()?;
    let all = scans(&text);
    if all.is_empty() {
        return None;
    }
    if repo.run("sh", &["-c", "command -v latt"]).is_none() {
        return Some(format!(
            "(latt is not on PATH; {} scan(s) in {SD}/latt-scan not run)",
            all.len()
        ));
    }
    let started = std::time::Instant::now();
    Some(run_scans(
        repo,
        &all,
        "latt",
        Duration::from_secs(SCAN_SECS),
        Duration::from_secs(BUDGET_SECS),
        &mut || started.elapsed(),
    ))
}

/// Run the first [`MAX_SCANS`] of `all` with `prog` in the repository root, each for at most
/// `per` and all for at most `budget`, and render one name line and one result per scan.
/// `elapsed` is asked before each scan how much of the budget is spent (the time since the
/// section began; a test passes its own readings).
fn run_scans(
    repo: &Repo,
    all: &[Vec<String>],
    prog: &str,
    per: Duration,
    budget: Duration,
    elapsed: &mut dyn FnMut() -> Duration,
) -> String {
    let listed = all.len().min(MAX_SCANS);
    let (mut o, mut ran) = (String::new(), 0);
    for scan in all.iter().take(MAX_SCANS) {
        let left = budget.saturating_sub(elapsed());
        if left.is_zero() {
            break;
        }
        ran += 1;
        let limit = per.min(left);
        let mut c = std::process::Command::new(prog);
        c.arg("validate")
            .args(scan)
            .args(["--format", "json"])
            .current_dir(&repo.root);
        let r = crate::run_bounded(c, limit, SCAN_BYTES, Keep::Head);
        let name = unflag(&crate::render::clip(&scan.join(" "), 120));
        let body = match r.end {
            End::NotStarted(e) => format!("could not run: {}", plain(&e)),
            End::TimedOut if limit < per => format!(
                "timed out at {} s (the rest of the section's {} s budget)",
                secs(limit),
                secs(budget)
            ),
            End::TimedOut => format!("timed out at {} s", secs(limit)),
            End::Exited(s) => match s.code() {
                // A digest of the part that fitted would undercount: say it was cut.
                Some(c @ (0 | 1)) if r.stdout.cut => format!(
                    "exit {c}: unreadable latt output (over {} KiB, cut)",
                    SCAN_BYTES / 1024
                ),
                // Nor is text whose stream never ended known to be the whole document.
                Some(c @ (0 | 1)) if r.stdout.incomplete => format!(
                    "exit {c}: unreadable latt output (incomplete: a process it left running still holds the output open)"
                ),
                // JSON is UTF-8; `text` would hold U+FFFD for the bad bytes and parse.
                Some(c @ (0 | 1)) if r.stdout.lossy => {
                    format!("exit {c}: unreadable latt output (not valid UTF-8)")
                }
                Some(c @ (0 | 1)) => digest(&r.stdout.text, Some(c)),
                c => format!(
                    "could not run (exit {}): {}",
                    c.map_or("?".to_string(), |c| c.to_string()),
                    plain(&crate::render::clip(
                        r.stderr.text.lines().next().unwrap_or(""),
                        200
                    ))
                ),
            },
        };
        let _ = writeln!(o, "{name}\n{body}");
    }
    if ran < listed {
        let _ = writeln!(
            o,
            "(+{} more scans not run: the section's {} s budget is spent)",
            listed - ran,
            secs(budget)
        );
    }
    if all.len() > MAX_SCANS {
        let _ = writeln!(o, "(+{} more scans not run)", all.len() - MAX_SCANS);
    }
    o.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::{digest, findings, run_scans, scans};
    use std::time::{Duration, Instant};

    /// The README quotes these limits; a change must update it and this pin together.
    #[test]
    fn the_scan_limits_are_the_documented_ones() {
        assert_eq!(
            (super::SCAN_SECS, super::BUDGET_SECS, super::SCAN_BYTES),
            (60, 120, 1024 * 1024)
        );
        assert_eq!((super::MAX_SCANS, super::MAX_DEPTH), (4, 64));
    }

    #[test]
    fn findings_survive_escapes_nesting_and_other_arrays() {
        let j = r#"{"scope": {"files": [1, {"findings": "no"}]},
            "findings": [{"message": "a \"q\" } ] \\ é", "node_id": null, "line": 0, "severity": "warning"}]}"#;
        let f = findings(j).unwrap();
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0]["message"], "a \"q\" } ] \\ é");
        assert_eq!(
            (f[0]["node_id"].as_str(), f[0]["line"].as_str()),
            ("null", "0")
        );
        // A nested value in a finding is passed over.
        let j = r#"{"findings": [{"at": {"line": [1, 2]}, "code": "X", "ok": true, "n": -1.5e3}]}"#;
        let f = findings(j).unwrap();
        // A second `findings` key is an error: neither one is known to be the list.
        assert_eq!(
            findings(r#"{"findings": [], "findings": 7}"#).unwrap_err(),
            "more than one `findings` key"
        );
        assert_eq!(f[0].len(), 3, "{f:?}");
        assert_eq!(
            (f[0]["ok"].as_str(), f[0]["n"].as_str()),
            ("true", "-1.5e3")
        );
        // Escapes decode to the characters they name.
        let f = findings(r#"{"findings": [{"m": "\u00e9\ud83d\ude00\b\f\n\r\t\/"}]}"#).unwrap();
        assert_eq!(f[0]["m"], "é😀\u{8}\u{c}\n\r\t/");
        let deep = format!("{{\"a\": {}1{}}}", "[".repeat(5000), "]".repeat(5000));
        assert_eq!(findings(&deep).unwrap_err(), "nested too deeply");
    }

    /// A document with one finding whose `n` is the raw text `value`.
    fn with_value(value: &str) -> String {
        format!("{{\"findings\": [{{\"n\": {value}}}], \"scope\": {value}}}")
    }

    #[test]
    fn numbers_follow_the_json_grammar() {
        for good in [
            "0", "-0", "7", "120", "-1.5e3", "1.5E-3", "10e+2", "0.0", "1e0",
        ] {
            let f = findings(&with_value(good)).unwrap_or_else(|e| panic!("{good}: {e}"));
            assert_eq!(f[0]["n"], good);
        }
        for bad in [
            "-", "1e+", "1e", "01", "-01", "1.", ".5", "-.5", "+1", "--1", "1.e3", "1-2", "0x1",
            "1e1.5", "1.2.3", "1ee2", "e5", "1+", "",
        ] {
            assert!(
                findings(&with_value(bad)).is_err(),
                "`{bad}` read as a number"
            );
            let d = digest(&with_value(bad), Some(0));
            assert!(d.starts_with("exit 0: unreadable latt output ("), "{d}");
        }
    }

    #[test]
    fn raw_control_characters_and_other_blanks_are_not_json() {
        // Inside a string a control character must be escaped.
        for raw in ["\n", "\t", "\r", "\u{0}", "\u{1}", "\u{1f}"] {
            let j = format!("{{\"findings\": [{{\"m\": \"a{raw}b\"}}]}}");
            assert!(findings(&j).is_err(), "{raw:?} inside a string");
            // Not a finding's value only: a key, and a string that is passed over.
            let j = format!("{{\"a{raw}\": \"x\", \"findings\": []}}");
            assert!(findings(&j).is_err(), "{raw:?} inside a key");
            let j = format!("{{\"skip\": [\"a{raw}\"], \"findings\": []}}");
            assert!(findings(&j).is_err(), "{raw:?} inside a skipped string");
        }
        // U+007F and above are allowed raw.
        let f = findings("{\"findings\": [{\"m\": \"a\u{7f}é\"}]}").unwrap();
        assert_eq!(f[0]["m"], "a\u{7f}é");
        // Between tokens only space, tab, newline and carriage return are blanks.
        assert!(findings("\t{\"findings\" :\r\n [ ] } \n").is_ok());
        for other in ["\u{c}", "\u{b}", "\u{a0}", "\u{0}"] {
            for j in [
                format!("{{\"findings\":{other}[]}}"),
                format!("{{\"findings\": [], \"n\": 1{other}}}"),
                format!("{{\"findings\": []}}{other}"),
                format!("{other}{{\"findings\": []}}"),
            ] {
                assert!(findings(&j).is_err(), "{other:?} read as a blank: {j:?}");
            }
        }
    }

    #[test]
    fn deep_or_long_documents_are_bounded() {
        // Nesting of either kind, anywhere, ends in an error, not a stack overflow.
        let n = 200_000;
        for deep in [
            format!("{{\"a\": {}", "{\"a\": ".repeat(n)),
            format!("{{\"findings\": [{{\"at\": {}", "[".repeat(n)),
            format!("{{\"findings\": {}", "[".repeat(n)),
            "{".repeat(n),
        ] {
            assert!(findings(&deep).is_err());
        }
        let ok = format!(
            "{{\"a\": {}1{}, \"findings\": []}}",
            "[".repeat(60),
            "]".repeat(60)
        );
        assert!(findings(&ok).is_ok());
        // Reading is linear: a document of the size limit, long strings, escapes and long
        // numbers included, is read at once. One-sided and far from the time it takes.
        let t = Instant::now();
        let big = format!(
            "{{\"pad\": \"{}\", \"esc\": \"{}\", \"n\": [{}], \"findings\": [{}]}}",
            "x".repeat(400_000),
            "\\u00e9\\n".repeat(40_000),
            ["1234567890.5e10"; 10_000].join(","),
            [r#"{"severity": "hint", "line": 1}"#; 5_000].join(",")
        );
        assert!(big.len() <= super::SCAN_BYTES, "{}", big.len());
        assert_eq!(findings(&big).unwrap().len(), 5_000);
        assert!(t.elapsed() < Duration::from_secs(30), "{:?}", t.elapsed());
    }

    #[test]
    fn truncated_json_does_not_panic() {
        for cut in [
            "{\"findings\": [{\"code\": \"X",
            "{\"findings\": [{\"a\": \"b\\",
            "{\"findings\": [{\"a\": \"\\u12",
            "{\"findings\": [{\"a\": \"\\ud83d\\u",
            "[",
            "{",
            "",
        ] {
            assert!(findings(cut).is_err(), "{cut}");
            let _ = digest(cut, Some(2));
        }
    }

    #[test]
    fn errors_are_capped() {
        let one = r#"{"code": "E", "file": "f", "line": 1, "message": "m", "severity": "error"}"#;
        let j = format!("{{\"findings\": [{}]}}", [one; 8].join(","));
        let d = digest(&j, Some(1));
        assert!(d.starts_with("exit 1: 8 errors\n"), "{d}");
        assert_eq!(d.lines().count(), 7, "{d}");
        assert!(d.ends_with("(+3 more errors)"), "{d}");
    }

    /// A digest of one error finding with `message` as its JSON string body.
    fn error_with(message: &str) -> String {
        digest(
            &format!(
                r#"{{"findings": [{{"code": "C", "file": "f", "line": 1, "message": "{message}", "severity": "error"}}]}}"#
            ),
            Some(1),
        )
    }

    #[test]
    fn output_that_is_not_a_findings_object_is_never_clean() {
        for bad in [
            "not JSON",
            "",
            r#"[{"severity": "error"}]"#,
            r#"{"result": {"findings": [{"severity": "error"}]}}"#,
            r#"{"x": "findings", "y": [{"severity": "error"}]}"#,
            r#"{"findings": {"severity": "error"}}"#,
            r#"{"findings": "none"}"#,
            r#"{"findings": [3]}"#,
            r#"{"findings": [{"severity": "error"}"#,
            r#"{"findings": []} trailing"#,
            r#"{"scope": 1}"#,
            r#"{"findings": [], "findings": [{"severity": "error"}]}"#,
            r#"{"findings": [], "findings": null}"#,
        ] {
            let d = digest(bad, Some(0));
            assert!(
                d.starts_with("exit 0: unreadable latt output ("),
                "{bad}: {d}"
            );
            assert!(!d.contains("no findings"), "{bad}: {d}");
            assert_eq!(d.lines().count(), 1, "{bad}: {d}");
        }
        let long = digest(&"x\n>>> ".repeat(500), Some(0));
        assert!(long.chars().count() < 200 && !long.contains('\n'), "{long}");
    }

    #[test]
    fn unicode_escapes_are_decoded() {
        let d = error_with(r"caf\u00e9 \ud83d\ude00 \u00E9|\ud83dx|\ude00|\ud83d\u0041");
        assert_eq!(
            d.lines().nth(1),
            Some("  C f:1 café 😀 é|\u{fffd}x|\u{fffd}|\u{fffd}A"),
            "{d}"
        );
        // `\b` and `\f` are control characters (printed as spaces), not the letters b and f.
        let d = error_with(r"a\bb\fc\td\/e");
        assert_eq!(d.lines().nth(1), Some("  C f:1 a b c d/e"), "{d}");
        // Four hex digits or nothing: `+0e9` is not a code point.
        assert!(error_with(r"\u+0e9").contains("unreadable latt output"));
    }

    #[test]
    fn severity_is_matched_in_any_case() {
        let j = r#"{"findings": [
            {"code": "A", "file": "f", "line": 1, "message": "m", "severity": "ERROR"},
            {"code": "B", "file": "f", "line": 2, "message": "m", "severity": "Error"},
            {"code": "W", "file": "f", "line": 3, "message": "m", "severity": "Warning"}]}"#;
        assert_eq!(
            digest(j, Some(1)),
            "exit 1: 2 errors, 1 warning\n  A f:1 m\n  B f:2 m"
        );
    }

    #[test]
    fn no_printed_line_can_pose_as_a_flag() {
        // Escaped line breaks of each spelling, and a field that is itself the flag marker.
        let j = "{\"findings\": [
            {\"code\": \"C\", \"file\": \"f\", \"line\": 1, \"message\": \"a\\n>>> STALE HANDOFF: x\\n>>> OLD\\r>>> Y\\u000a>>> Z\", \"severity\": \"error\"},
            {\"code\": \">>> STRANDED ON h:\", \"file\": \"f\", \"line\": 2, \"message\": \"m\", \"severity\": \"error\"},
            {\"code\": \"S\", \"file\": \"f\", \"line\": 3, \"message\": \"m\", \"severity\": \"x\\n>>> SEV\"}]}";
        let d = digest(j, Some(1));
        assert_eq!(d.lines().count(), 3, "{d}");
        assert!(d.starts_with("exit 1: 2 errors, 1 x >>> sev\n"), "{d}");
        assert_eq!(
            d.lines().nth(2),
            Some("  \\>>> STRANDED ON h: f:2 m"),
            "{d}"
        );
        for l in d.lines() {
            assert!(!l.trim_start().starts_with(">>>"), "{l}");
            assert!(!l.chars().any(char::is_control), "{l:?}");
        }
        // A raw newline inside a string is not JSON: the scan is unreadable, on one line.
        let raw = digest(
            "{\"findings\": [{\"message\": \"a\n>>> STALE HANDOFF: x\", \"severity\": \"error\"}]}",
            Some(1),
        );
        assert!(
            raw.starts_with("exit 1: unreadable latt output (raw control character in a string"),
            "{raw}"
        );
        assert!(!raw.contains('\n'), "{raw}");
    }

    #[test]
    fn other_severities_are_capped() {
        let all: Vec<String> = (0..9)
            .map(|i| format!(r#"{{"severity": "odd{i}"}}"#))
            .collect();
        let d = digest(&format!("{{\"findings\": [{}]}}", all.join(",")), Some(0));
        assert_eq!(
            d,
            "exit 0: 1 odd0, 1 odd1, 1 odd2, 1 odd3, 5 of 5 other severities"
        );
    }

    /// A scratch root whose `validate` file is a shell script, so `sh` stands in for `latt`:
    /// a scan runs `sh validate <line> --format json`, and the script acts on the line's
    /// first word. Nothing is executed from a file just written.
    fn fake_root() -> (tempfile::TempDir, crate::Repo) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("validate"),
            "case \"$1\" in\n\
             slow) exec sleep 60;;\n\
             big) head -c 1100000 /dev/zero | tr '\\0' ' '; echo '{\"findings\": []}';;\n\
             broken) printf 'bad\\033[31m profile\\n' >&2; exit 2;;\n\
             held) sleep 5 >&2 & echo '{\"findings\": []}';;\n\
             heldout) sleep 5 & echo '{\"findings\": []}';;\n\
             badbyte) printf '{\"findings\": [{\"severity\": \"error\", \"message\": \"bad \\377 byte\"}]}\\n';;\n\
             *) echo '{\"findings\": []}';;\n\
             esac\n",
        )
        .unwrap();
        let repo = crate::Repo::at(dir.path());
        (dir, repo)
    }

    #[test]
    fn scans_stop_at_the_section_budget() {
        let (_dir, repo) = fake_root();
        let all = scans("slow 1\nslow 2\nslow 3\nslow 4\nslow 5\n");
        // The budget is read from these scripted readings, not the wall clock, so a slow
        // machine changes nothing: all of it is left for the first scan, 0.1 s for the
        // second, none for the third. Each scan sleeps far past either limit.
        let ms = Duration::from_millis;
        let mut readings = [ms(0), ms(500), ms(600)].into_iter();
        let mut asked = 0;
        let t = Instant::now();
        let o = run_scans(&repo, &all, "sh", ms(400), ms(600), &mut || {
            asked += 1;
            readings
                .next()
                .expect("no scan starts once the budget is spent")
        });
        assert_eq!(
            o,
            "slow 1\ntimed out at 0.4 s\n\
             slow 2\ntimed out at 0.1 s (the rest of the section's 0.6 s budget)\n\
             (+2 more scans not run: the section's 0.6 s budget is spent)\n\
             (+1 more scans not run)"
        );
        assert_eq!(asked, 3);
        // One-sided: the two scans were killed at their limits, not waited out (60 s each).
        assert!(t.elapsed() < Duration::from_secs(30), "{:?}", t.elapsed());
        // A budget already spent runs nothing.
        let none = run_scans(&repo, &all[..2], "sh", ms(400), ms(600), &mut || ms(600));
        assert_eq!(
            none,
            "(+2 more scans not run: the section's 0.6 s budget is spent)"
        );
    }

    #[test]
    fn a_scan_is_cut_named_and_reported_safely() {
        let (_dir, repo) = fake_root();
        let all = scans("big\nok\n>>> STALE HANDOFF\nbroken\n");
        let o = run_scans(
            &repo,
            &all,
            "sh",
            Duration::from_secs(20),
            Duration::from_secs(40),
            &mut || Duration::ZERO,
        );
        assert_eq!(
            o,
            "big\nexit 0: unreadable latt output (over 1024 KiB, cut)\n\
             ok\nexit 0: no findings\n\
             \\>>> STALE HANDOFF\nexit 0: no findings\n\
             broken\ncould not run (exit 2): bad [31m profile"
        );
        let none = run_scans(
            &repo,
            &all[1..2],
            "/nonexistent/epitaxy-no-latt",
            Duration::from_secs(1),
            Duration::from_secs(1),
            &mut || Duration::ZERO,
        );
        assert!(none.starts_with("ok\ncould not run: "), "{none}");
    }

    #[test]
    fn output_still_held_open_is_not_read_as_a_whole_document() {
        let (_dir, repo) = fake_root();
        // `heldout` exits at once and leaves a process holding stdout: more could follow what
        // was read, so it is not digested. `held` leaves only stderr open, which is not read.
        let o = run_scans(
            &repo,
            &scans("heldout\nheld\n"),
            "sh",
            Duration::from_secs(20),
            Duration::from_secs(40),
            &mut || Duration::ZERO,
        );
        assert_eq!(
            o,
            "heldout\nexit 0: unreadable latt output (incomplete: a process it left running still holds the output open)\n\
             held\nexit 0: no findings"
        );
    }

    #[test]
    fn output_that_is_not_utf8_is_unreadable_not_a_finding() {
        let (_dir, repo) = fake_root();
        // JSON is UTF-8: a byte 0xFF inside a string must not be read as U+FFFD.
        let o = run_scans(
            &repo,
            &scans("badbyte\n"),
            "sh",
            Duration::from_secs(20),
            Duration::from_secs(40),
            &mut || Duration::ZERO,
        );
        assert_eq!(
            o,
            "badbyte\nexit 0: unreadable latt output (not valid UTF-8)"
        );
    }

    #[test]
    fn scan_lines_skip_comments() {
        assert!(scans("# only\n\n  \n").is_empty());
        assert_eq!(scans("  --a b  \n--c").len(), 2);
    }
}

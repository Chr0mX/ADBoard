//! Which lines of a screen a step's match finds. `contains`, `exact` and
//! `regex` are the text steps' own matching (`ocr::find_matches`); `fuzzy`
//! allows for what OCR gets wrong.

use super::schema::{MatchMode, MatchSpec};
use crate::ocr::{self, Area, TextLine, TextQuery};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    /// The matched text as read.
    pub text: String,
    /// What a "save text" step keeps: a pattern's first group, else the whole line.
    pub value: String,
    /// 1.0 except in fuzzy mode.
    pub similarity: f64,
    /// The engine's own, when it reports one.
    pub confidence: Option<f32>,
    /// 0–1 of the whole screen.
    pub area: Area,
    /// Index into the screen's lines.
    pub line: usize,
}

/// Every match, best first (then in reading order).
pub fn find(lines: &[TextLine], spec: &MatchSpec) -> Result<Vec<Found>, String> {
    let sure = |line: &TextLine| line.confidence.is_none_or(|c| f64::from(c) >= spec.min_confidence);
    if spec.mode != MatchMode::Fuzzy {
        let mode = match spec.mode {
            MatchMode::Exact => "exact",
            MatchMode::Regex => "regex",
            _ => "contains",
        };
        let query = TextQuery { texts: spec.texts.clone(), mode: mode.into(), case_sensitive: spec.case_sensitive };
        return Ok(ocr::find_matches(lines, &query)?
            .into_iter()
            .filter(|m| sure(&lines[m.line]))
            .map(|m| Found { similarity: 1.0, confidence: lines[m.line].confidence, area: m.area, line: m.line, text: m.text, value: m.value })
            .collect());
    }

    let needles: Vec<Vec<char>> = spec
        .texts
        .iter()
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|t| !t.is_empty())
        .map(|t| t.chars().map(|c| fold(c, spec.case_sensitive)).collect())
        .collect();
    let mut out: Vec<(usize, Found)> = Vec::new();
    for (index, line) in lines.iter().enumerate().filter(|(_, l)| sure(l)) {
        let chars: Vec<char> = line.text.chars().collect();
        let hay: Vec<char> = chars.iter().map(|&c| fold(c, spec.case_sensitive)).collect();
        for needle in &needles {
            let (distance, start, end) = closest(&hay, needle);
            if start >= end {
                continue;
            }
            let similarity = (1.0 - distance as f64 / needle.len() as f64).max(0.0);
            // One wrong letter of two is another word: short texts must be whole.
            let needed = if needle.len() <= 2 { 1.0 } else { spec.min_similarity };
            if similarity + 1e-9 < needed {
                continue;
            }
            let found = Found { text: chars[start..end].iter().collect(), value: line.text.clone(), similarity, confidence: line.confidence, area: ocr::span_area(line, start, end), line: index };
            out.push((start, found));
        }
    }
    out.sort_by(|a, b| b.1.similarity.total_cmp(&a.1.similarity).then(a.1.line.cmp(&b.1.line)).then(a.0.cmp(&b.0)));
    out.dedup_by(|a, b| a.0 == b.0 && a.1.line == b.1.line);
    Ok(out.into_iter().map(|(_, f)| f).collect())
}

/// All text of the screen (or area) as one match, in reading order.
pub fn everything(lines: &[TextLine]) -> Option<Found> {
    let first = lines.first()?;
    let area = lines.iter().skip(1).fold(first.area, |all, line| all.union(&line.area));
    let text = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");
    Some(Found { value: text.clone(), text, similarity: 1.0, confidence: None, area, line: 0 })
}

/// Folds what OCR commonly confuses: `0`/`O`, and `1`/`l`/`I`/`|`.
fn fold(c: char, case_sensitive: bool) -> char {
    if case_sensitive {
        match c {
            '0' => 'O',
            '1' | 'I' | '|' => 'l',
            c => c,
        }
    } else {
        match c.to_lowercase().next().unwrap_or(c) {
            '0' => 'o',
            '1' | 'i' | '|' => 'l',
            c => c,
        }
    }
}

/// The stretch of `hay` closest to `needle` by edit distance, as
/// `(distance, start, end)` (Sellers' approximate substring search).
fn closest(hay: &[char], needle: &[char]) -> (usize, usize, usize) {
    let n = needle.len();
    // For each prefix of the needle: the distance, and where in `hay` that stretch began.
    let mut column: Vec<(usize, usize)> = (0..=n).map(|j| (j, 0)).collect();
    let mut best = (n, 0, 0);
    for (i, &h) in hay.iter().enumerate() {
        let mut diagonal = column[0];
        column[0] = (0, i + 1);
        for j in 1..=n {
            let above = column[j];
            let substitute = (diagonal.0 + usize::from(needle[j - 1] != h), diagonal.1);
            let extra = (above.0 + 1, above.1);
            let missing = (column[j - 1].0 + 1, column[j - 1].1);
            column[j] = [substitute, extra, missing].into_iter().min_by_key(|(d, _)| *d).expect("three ways");
            diagonal = above;
        }
        // As close but nearer the needle's length wins: the whole word, not all but its last letter.
        let found = (column[n].0, column[n].1, i + 1);
        let off = |m: (usize, usize, usize)| (m.2 - m.1).abs_diff(n);
        if found.0 < best.0 || (found.0 == best.0 && off(found) < off(best)) {
            best = found;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(texts: &[&str]) -> Vec<TextLine> {
        texts
            .iter()
            .enumerate()
            .map(|(i, t)| TextLine { text: t.to_string(), area: Area { x: 0.1, y: 0.1 * i as f64, width: 0.01 * t.chars().count() as f64, height: 0.02 }, confidence: None, chars: Vec::new() })
            .collect()
    }

    fn spec(texts: &[&str], mode: MatchMode) -> MatchSpec {
        MatchSpec::new(texts, mode)
    }

    fn texts(found: &[Found]) -> Vec<&str> {
        found.iter().map(|f| f.text.as_str()).collect()
    }

    #[test]
    fn contains_exact_and_regex_follow_the_text_steps() {
        let screen = lines(&["Bookmark", "Cancel OK", "Coins: 1,250"]);
        assert_eq!(texts(&find(&screen, &spec(&["ok"], MatchMode::Contains)).unwrap()), ["ok", "OK"]);
        assert_eq!(texts(&find(&screen, &spec(&["ok"], MatchMode::Exact)).unwrap()), ["OK"]);
        assert_eq!(texts(&find(&screen, &spec(&[r"coins:\s*[\d,]+"], MatchMode::Regex)).unwrap()), ["Coins: 1,250"]);
        assert!(find(&screen, &spec(&["("], MatchMode::Regex)).is_err());
    }

    #[test]
    fn fuzzy_forgives_zero_o_and_one_l() {
        let screen = lines(&["L0g 0ut", "Pay 1ater", "C0NTINUE"]);
        for (query, read) in [("Log out", "L0g 0ut"), ("Pay later", "Pay 1ater"), ("continue", "C0NTINUE")] {
            assert!(find(&screen, &spec(&[query], MatchMode::Contains)).unwrap().is_empty(), "{query}");
            let found = find(&screen, &spec(&[query], MatchMode::Fuzzy)).unwrap();
            assert_eq!((found[0].text.as_str(), found[0].similarity), (read, 1.0), "{query}");
        }
        assert_eq!(find(&lines(&["0K"]), &spec(&["OK"], MatchMode::Fuzzy)).unwrap().len(), 1);
    }

    #[test]
    fn fuzzy_scores_typos_and_refuses_what_is_too_far() {
        let screen = lines(&["Sattongs", "Open Sett1ngz now"]);
        let found = find(&screen, &spec(&["Settings"], MatchMode::Fuzzy)).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!((found[0].line, found[0].text.as_str()), (1, "Sett1ngz"));
        assert!((found[0].similarity - 0.875).abs() < 1e-9);
        // "Sett1ngz" is chars 5..13 of the 17-char line.
        assert!((found[0].area.x - 0.15).abs() < 1e-9 && (found[0].area.width - 0.08).abs() < 1e-9, "{:?}", found[0].area);
        let mut loose = spec(&["Settings"], MatchMode::Fuzzy);
        loose.min_similarity = 0.7;
        assert_eq!(find(&screen, &loose).unwrap().iter().map(|f| f.line).collect::<Vec<_>>(), [1, 0], "best first");
        assert!(find(&lines(&["On"]), &spec(&["OK"], MatchMode::Fuzzy)).unwrap().is_empty(), "short texts must be whole");
        assert!(find(&lines(&[""]), &spec(&["OK"], MatchMode::Fuzzy)).unwrap().is_empty());
    }

    #[test]
    fn confidence_filters_only_where_the_engine_reports_it() {
        let mut screen = lines(&["Sign in", "Sign in"]);
        screen[0].confidence = Some(0.4);
        let mut wanted = spec(&["Sign in"], MatchMode::Contains);
        wanted.min_confidence = 0.8;
        let found = find(&screen, &wanted).unwrap();
        assert_eq!((found.len(), found[0].line, found[0].confidence), (1, 1, None));
    }
}

//! The elements an Android app says are on its screen (`uiautomator dump`), and which of them a step means.
//!
//! This is the tree Android's accessibility services see: texts, descriptions of buttons without text, and the ids the
//! app's developers gave them. It needs no OCR and no picture, but only ordinary Android views have it: a game drawn on
//! one surface shows as a single empty element. iPhones have nothing like it over ADB.

use super::matching::Found;
use super::schema::{MatchMode, NodeSpec};
use crate::ocr::Area;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use quick_xml::XmlVersion;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

/// `uiautomator` waits up to 10 s itself for the screen to hold still.
const DUMP_TIMEOUT: Duration = Duration::from_secs(12);
/// A larger answer is not a screen.
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_NODES: usize = 5_000;
const MAX_TEXT: usize = 500;

/// One element that shows something or has a name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiNode {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// What a screen reader says for it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub content_desc: String,
    /// `package:id/name`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub resource_id: String,
    /// `android.widget.Button` …
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub class: String,
    pub enabled: bool,
    /// The element's own flag: the text inside a row that reacts to touch is not itself clickable.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clickable: bool,
    /// How far down the tree it is; the root elements are 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub depth: u32,
    /// 0–1 of the screen.
    #[serde(rename = "box")]
    pub area: Area,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// Which elements of a dump to keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// Those a flow can name: with a text, a description or an id.
    Named,
    /// Every element on the screen.
    Every,
}

/// `[left,top][right,bottom]` in pixels.
fn bounds(text: &str) -> Option<[f64; 4]> {
    let mut numbers = text.split(['[', ']', ',']).filter(|p| !p.is_empty()).map(|p| p.trim().parse::<f64>().ok().filter(|n| n.abs() < 1e6));
    let out = [numbers.next()??, numbers.next()??, numbers.next()??, numbers.next()??];
    numbers.next().is_none().then_some(out)
}

/// An attribute as text: XML's own entities resolved (others stay as written), white space collapsed, not too long.
fn attribute(element: &BytesStart, name: &str) -> String {
    let value = element.try_get_attribute(name).ok().flatten().map(|a| a.normalized_value(XmlVersion::Implicit1_0).unwrap_or(a.value.clone()).into_owned()).unwrap_or_default();
    value.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_TEXT).collect()
}

/// The named elements of a dump on a `screen` of this size.
#[cfg(test)]
pub fn parse(dump: &str, screen: (u32, u32)) -> Result<Vec<UiNode>, String> {
    parse_keeping(dump, screen, Keep::Named)
}

/// The elements of a dump that `keep` asks for. Only elements are looked at: no document type, no entities of the
/// file's own, nothing outside it.
pub fn parse_keeping(dump: &str, screen: (u32, u32), keep: Keep) -> Result<Vec<UiNode>, String> {
    let start = dump.find("<hierarchy").ok_or_else(|| why_empty(dump))?;
    if dump.len() > MAX_BYTES {
        return Err("the phone's answer is too large to be a screen".into());
    }
    let (width, height) = (f64::from(screen.0.max(1)), f64::from(screen.1.max(1)));
    let mut reader = Reader::from_str(&dump[start..]);
    let mut out = Vec::new();
    let mut seen = 0;
    // Elements open around the one being read.
    let mut depth = 0u32;
    loop {
        match reader.read_event() {
            Ok(event @ (Event::Start(_) | Event::Empty(_))) => {
                let (e, opens) = match &event {
                    Event::Start(e) => (e, true),
                    Event::Empty(e) => (e, false),
                    _ => unreachable!(),
                };
                if e.name().as_ref() != "node" {
                    continue;
                }
                let at = depth;
                if opens {
                    depth += 1;
                }
                seen += 1;
                if seen > MAX_NODES {
                    break;
                }
                let node = |area| UiNode {
                    text: attribute(e, "text"),
                    content_desc: attribute(e, "content-desc"),
                    resource_id: attribute(e, "resource-id"),
                    class: attribute(e, "class"),
                    enabled: attribute(e, "enabled") != "false",
                    clickable: attribute(e, "clickable") == "true",
                    depth: at,
                    area,
                };
                let area = bounds(&attribute(e, "bounds")).and_then(|[l, t, r, b]| Area { x: l / width, y: t / height, width: (r - l) / width, height: (b - t) / height }.clamped());
                let named = |n: &UiNode| !(n.text.is_empty() && n.content_desc.is_empty() && n.resource_id.is_empty());
                if let Some(node) = area.map(node).filter(|n| keep == Keep::Every || named(n)) {
                    out.push(node);
                }
            }
            Ok(Event::End(e)) if e.name().as_ref() == "node" => depth = depth.saturating_sub(1),
            Ok(Event::End(e)) if e.name().as_ref() == "hierarchy" => break,
            Ok(Event::Eof) => return Err("the phone's list of elements ends in the middle".into()),
            Ok(_) => {}
            Err(error) => return Err(format!("the phone's list of elements is damaged: {error}")),
        }
    }
    Ok(out)
}

/// What `uiautomator` said instead of a list.
fn why_empty(answer: &str) -> String {
    let said = answer.trim();
    if said.contains("could not get idle state") {
        return "the screen never holds still (a video or a game), so Android lists no elements. Use a picture or text instead".into();
    }
    if said.contains("null root node") {
        return "Android lists no elements on this screen (it may be locked or protected)".into();
    }
    if said.contains("not found") || said.contains("inaccessible") {
        return "this phone has no uiautomator".into();
    }
    match said.lines().rfind(|l| !l.trim().is_empty()) {
        Some(line) => format!("the phone gave no list of elements: {}", line.trim().chars().take(200).collect::<String>()),
        None => "the phone gave no list of elements".into(),
    }
}

/// The elements on a phone's screen right now that a flow can name.
pub async fn dump(adb: &Path, serial: &str, screen: (u32, u32)) -> Result<Vec<UiNode>, String> {
    dump_keeping(adb, serial, screen, Keep::Named).await
}

/// The same, with the elements `keep` asks for.
pub async fn dump_keeping(adb: &Path, serial: &str, screen: (u32, u32), keep: Keep) -> Result<Vec<UiNode>, String> {
    let ask = |command: &'static str| async move {
        let args = ["-s", serial, "exec-out", command].map(String::from);
        tokio::time::timeout(DUMP_TIMEOUT, crate::device_ops::adb_bytes(adb, &args))
            .await
            .map_err(|_| format!("the phone did not list its elements within {} s", DUMP_TIMEOUT.as_secs()))?
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    };
    let mut answer = ask("uiautomator dump /dev/tty 2>&1").await?;
    // Some phones cannot write to the terminal: through a file instead.
    if !answer.contains("<hierarchy") && answer.contains("dumped to") {
        answer = ask("f=/data/local/tmp/adboard-ui.xml; uiautomator dump $f >/dev/null 2>&1; cat $f; rm -f $f").await?;
    }
    tokio::task::spawn_blocking(move || parse_keeping(&answer, screen, keep)).await.map_err(|e| e.to_string())?
}

/// Does `spec` name anything?
pub fn names_something(spec: &NodeSpec) -> bool {
    [&spec.text, &spec.content_desc, &spec.resource_id].into_iter().any(|t| !t.trim().is_empty())
}

struct Test {
    wanted: String,
    mode: MatchMode,
    case_sensitive: bool,
    pattern: Option<regex::Regex>,
}

impl Test {
    fn new(wanted: &str, spec: &NodeSpec) -> Result<Option<Self>, String> {
        let wanted = wanted.trim();
        if wanted.is_empty() {
            return Ok(None);
        }
        let pattern = (spec.mode == MatchMode::Regex)
            .then(|| crate::ocr::compile(&crate::ocr::TextQuery { texts: vec![wanted.into()], mode: "regex".into(), case_sensitive: spec.case_sensitive }))
            .transpose()?
            .and_then(|mut all| all.pop());
        let wanted = if spec.case_sensitive { wanted.to_string() } else { wanted.to_lowercase() };
        Ok(Some(Self { wanted, mode: spec.mode, case_sensitive: spec.case_sensitive, pattern }))
    }

    /// What to store when it fits: a pattern's first group, else the whole text.
    fn value(&self, text: &str) -> Option<String> {
        if let Some(pattern) = &self.pattern {
            let groups = pattern.captures(text)?;
            return Some(groups.get(1).unwrap_or(groups.get(0)?).as_str().to_string());
        }
        let folded = if self.case_sensitive { text.to_string() } else { text.to_lowercase() };
        let fits = if self.mode == MatchMode::Exact { folded.trim() == self.wanted } else { folded.contains(&self.wanted) };
        fits.then(|| text.to_string())
    }
}

/// The elements that fit everything `spec` names and whose middle is in `roi`, in the order the app lists them; ones
/// that can be used come first.
pub fn find(nodes: &[UiNode], roi: Area, spec: &NodeSpec) -> Result<Vec<Found>, String> {
    let (text, desc) = (Test::new(&spec.text, spec)?, Test::new(&spec.content_desc, spec)?);
    let id = spec.resource_id.trim();
    if text.is_none() && desc.is_none() && id.is_empty() {
        return Err("name the element: its text, description or id".into());
    }
    let mut out: Vec<(bool, Found)> = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        // `login` means `com.example:id/login`.
        if !id.is_empty() && node.resource_id != id && node.resource_id.rsplit_once('/').is_none_or(|(_, name)| name != id) {
            continue;
        }
        if !roi.contains(node.area.center()) {
            continue;
        }
        let checked = |test: &Option<Test>, shown: &str| test.as_ref().map(|t| t.value(shown));
        let (by_text, by_desc) = (checked(&text, &node.text), checked(&desc, &node.content_desc));
        if by_text == Some(None) || by_desc == Some(None) {
            continue;
        }
        let shown = if node.text.is_empty() { &node.content_desc } else { &node.text };
        let value = by_text.flatten().or(by_desc.flatten()).unwrap_or_else(|| shown.clone());
        let label = if shown.is_empty() { node.resource_id.clone() } else { shown.clone() };
        out.push((node.enabled, Found { text: label, value, similarity: 1.0, confidence: None, area: node.area, line: index }));
    }
    out.sort_by_key(|(enabled, _)| !enabled);
    Ok(out.into_iter().map(|(_, found)| found).collect())
}

/// The mock fleet's elements: its sample texts, each with an id.
pub fn mock() -> Vec<UiNode> {
    crate::ocr::mock_lines(Area::FULL)
        .into_iter()
        .map(|line| UiNode {
            resource_id: format!("com.adboard.mock:id/{}", line.text.to_lowercase().replace(|c: char| !c.is_ascii_alphanumeric(), "_").trim_matches('_')),
            text: line.text,
            content_desc: String::new(),
            class: "android.widget.TextView".into(),
            enabled: true,
            clickable: true,
            depth: 1,
            area: line.area,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As `uiautomator dump /dev/tty` prints it, shortened.
    const LOGIN: &str = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?><hierarchy rotation="0"><node index="0" text="" resource-id="" class="android.widget.FrameLayout" package="com.example" content-desc="" checkable="false" enabled="true" bounds="[0,0][1080,2400]"><node index="0" text="Terms &amp; privacy &lt;new&gt;" resource-id="com.example:id/terms" class="android.widget.TextView" content-desc="" enabled="true" bounds="[100,300][980,360]" /><node index="1" text="Log in" resource-id="com.example:id/login" class="android.widget.Button" content-desc="" enabled="false" bounds="[100,1200][980,1320]" /><node index="2" text="Log in" resource-id="com.example:id/login_big" class="android.widget.Button" content-desc="" enabled="true" bounds="[100,1400][980,1520]" /><node index="3" text="" resource-id="" class="android.widget.ImageButton" content-desc="Navigate up" enabled="true" bounds="[0,80][140,220]" /><node index="4" text="Code: 4821&#10;valid 5 min" resource-id="" class="android.widget.TextView" content-desc="" enabled="true" bounds="[100,1700][980,1800]" /><node index="5" text="gone" resource-id="" class="x" content-desc="" enabled="true" bounds="[0,0][0,0]" /></node></hierarchy>UI hierchary dumped to: /dev/tty
"#;

    #[test]
    fn a_full_tree_keeps_every_element_with_its_depth() {
        let every = parse_keeping(LOGIN, (1080, 2400), Keep::Every).unwrap();
        let named = parse(LOGIN, (1080, 2400)).unwrap();
        // The frame has no name; the element with no size is in neither.
        assert_eq!((every.len(), named.len()), (6, 5));
        assert_eq!((every[0].depth, every[0].class.as_str()), (0, "android.widget.FrameLayout"));
        assert!(every[1..].iter().all(|n| n.depth == 1), "{every:?}");
        assert_eq!(&every[1..], &named[..]);
    }

    fn spec(change: impl Fn(&mut NodeSpec)) -> NodeSpec {
        let mut spec = NodeSpec::default();
        change(&mut spec);
        spec
    }

    #[test]
    fn a_dump_becomes_named_elements_with_places() {
        let nodes = parse(LOGIN, (1080, 2400)).unwrap();
        assert_eq!(nodes.len(), 5, "the empty frame and the element without a size are left out");
        assert_eq!(nodes[0].text, "Terms & privacy <new>");
        assert_eq!(nodes[4].text, "Code: 4821 valid 5 min");
        let up = &nodes[3];
        assert_eq!((up.content_desc.as_str(), up.class.as_str()), ("Navigate up", "android.widget.ImageButton"));
        assert!((up.area.width - 140.0 / 1080.0).abs() < 1e-9 && (up.area.y - 80.0 / 2400.0).abs() < 1e-9);
    }

    #[test]
    fn elements_are_found_by_text_description_or_id() {
        let nodes = parse(LOGIN, (1080, 2400)).unwrap();
        let ids = |s: &NodeSpec| find(&nodes, Area::FULL, s).unwrap().iter().map(|f| f.line).collect::<Vec<_>>();
        assert_eq!(ids(&spec(|s| s.text = "log IN".into())), [2, 1], "the one that can be pressed comes first");
        assert_eq!(ids(&spec(|s| s.resource_id = "login".into())), [1]);
        assert_eq!(ids(&spec(|s| s.resource_id = "com.example:id/login_big".into())), [2]);
        assert_eq!(ids(&spec(|s| s.content_desc = "navigate".into())), [3]);
        assert_eq!(ids(&spec(|s| (s.text, s.resource_id) = ("Log in".into(), "terms".into()))), [0; 0], "all that is named has to fit");
        assert_eq!(ids(&spec(|s| (s.text, s.mode) = ("Log".into(), MatchMode::Exact))), [0; 0]);
        let code = find(&nodes, Area::FULL, &spec(|s| (s.text, s.mode) = (r"code: (\d+)".into(), MatchMode::Regex))).unwrap();
        assert_eq!((code[0].value.as_str(), code[0].text.as_str()), ("4821", "Code: 4821 valid 5 min"));
        let bottom = Area { x: 0.0, y: 0.55, width: 1.0, height: 0.45 };
        assert_eq!(find(&nodes, bottom, &spec(|s| s.text = "log in".into())).unwrap().len(), 1);
        assert!(find(&nodes, Area::FULL, &NodeSpec::default()).unwrap_err().contains("name the element"));
        assert!(find(&nodes, Area::FULL, &spec(|s| (s.text, s.mode) = ("(".into(), MatchMode::Regex))).is_err());
    }

    #[test]
    fn a_damaged_or_empty_answer_says_what_is_wrong() {
        for (answer, why) in [
            ("ERROR: could not get idle state.\n", "never holds still"),
            ("ERROR: null root node returned by UiTestAutomationBridge.", "locked or protected"),
            ("/system/bin/sh: uiautomator: inaccessible or not found", "no uiautomator"),
            ("", "gave no list"),
            ("something else\n\n", "something else"),
            (&LOGIN[..LOGIN.len() / 2], "damaged"),
            ("<hierarchy><node text=\"a\" bounds=\"[0,0][9,9]\">", "ends in the middle"),
            ("<hierarchy><node text=\"a\"", "damaged"),
            ("<hierarchy><node text=\"a\" bounds=\"[0,0][9,9]\"></wrong></hierarchy>", "damaged"),
        ] {
            let error = parse(answer, (1080, 2400)).unwrap_err();
            assert!(error.contains(why), "{answer:?}: {error}");
        }
        assert_eq!(parse("<hierarchy rotation=\"0\"></hierarchy>", (0, 0)), Ok(Vec::new()));
        // An element without a usable place is left out; entities of the file's own are never resolved.
        let odd = r#"<hierarchy><node text="&bomb;" resource-id="a" bounds="[0,0][9,9]"/><node text="b" bounds="[1,2]"/><node text="c" bounds="[0,0][nan,9]"/><node text="d & e" bounds="[0,0][9,9]"/></hierarchy>"#;
        let nodes = parse(odd, (10, 10)).unwrap();
        assert_eq!(nodes.iter().map(|n| (n.text.as_str(), n.resource_id.as_str())).collect::<Vec<_>>(), [("&bomb;", "a"), ("d & e", "")]);
    }

    #[test]
    fn a_huge_dump_is_cut_off() {
        let many: String = (0..MAX_NODES + 50).map(|i| format!("<node text=\"{i}\" bounds=\"[0,0][9,9]\"/>")).collect();
        assert_eq!(parse(&format!("<hierarchy>{many}</hierarchy>"), (10, 10)).unwrap().len(), MAX_NODES);
        assert!(parse(&format!("<hierarchy>{}", " ".repeat(MAX_BYTES)), (10, 10)).unwrap_err().contains("too large"));
    }
}

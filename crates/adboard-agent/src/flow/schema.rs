//! The flow macro schema (v2). One definition for the engine and the API; the
//! web studio only edits this JSON and asks the agent to check it.
//!
//! All positions and areas are 0–1 of the screen in its current rotation, so a
//! flow survives other resolutions, densities and navigation bars. A tab with a
//! `flow` runs on the flow engine; tabs without one stay on the original
//! runner (`macro_runner`).

use serde::{Deserialize, Serialize};

pub const SCHEMA: u32 = 2;

pub const MAX_DEFINED_STEPS: usize = 200;
pub const MAX_RULES: usize = 10;
pub const MAX_TEXTS: usize = 10;
pub const MAX_TEXT_CHARS: usize = 200;
/// Longest text one step types (one scrcpy text message).
pub const MAX_TYPED_BYTES: usize = 300;
pub const MAX_EXECUTED_STEPS: u64 = 10_000;
pub const MIN_RUNTIME_MS: u64 = 1_000;
pub const MAX_RUNTIME_MS: u64 = 86_400_000;
pub const MIN_FRAME_AGE_MS: u64 = 500;
pub const MAX_FRAME_AGE_MS: u64 = 60_000;
pub const DEFAULT_FRAME_AGE_MS: u64 = 5_000;
pub const MIN_POLL_MS: u64 = 250;
pub const MAX_POLL_MS: u64 = 60_000;
pub const MAX_TIMEOUT_MS: u64 = 600_000;
pub const MAX_RETRIES: u32 = 20;
pub const MAX_BACKOFF_MS: u64 = 60_000;
pub const MAX_DELAY_MS: u64 = 3_600_000;
/// Values one flow can keep under a name.
pub const MAX_VARIABLES: usize = 32;
/// Pictures of one flow together, as base64.
pub const MAX_TEMPLATE_CHARS: usize = 1_500_000;
/// A screenshot step's name, folders and caption, before values are filled in.
pub const MAX_TAG_CHARS: usize = 120;
pub const MAX_SUBFOLDER_CHARS: usize = 120;
pub const MAX_SUBFOLDERS: usize = 3;
pub const MAX_CAPTION_CHARS: usize = 300;
pub const MAX_DISCORD_COOLDOWN_SECS: u64 = 86_400;
pub const DEFAULT_TAG: &str = "{macro}_{step}_{ts}";
/// What a screenshot step can fill in besides saved values.
pub const SHOT_WORDS: &[&str] = &["model", "device", "macro", "step", "date", "ts"];
pub const MIN_LONG_PRESS_MS: u64 = 300;
/// Kept short so a press already on the phone ends soon after Stop.
pub const MAX_PRESS_MS: u64 = 10_000;
pub const MIN_TAP_MS: u64 = 10;
pub const MIN_SWIPE_MS: u64 = 50;

/// The keys a flow may send, with their Android key codes. POWER is left out:
/// it toggles, so `SLEEP` and `WAKEUP` say which way.
pub const KEYS: &[(&str, u32)] = &[
    ("HOME", 3),
    ("BACK", 4),
    ("DPAD_UP", 19),
    ("DPAD_DOWN", 20),
    ("DPAD_LEFT", 21),
    ("DPAD_RIGHT", 22),
    ("DPAD_CENTER", 23),
    ("VOLUME_UP", 24),
    ("VOLUME_DOWN", 25),
    ("TAB", 61),
    ("SPACE", 62),
    ("ENTER", 66),
    ("DEL", 67),
    ("MENU", 82),
    ("SEARCH", 84),
    ("MEDIA_PLAY_PAUSE", 85),
    ("PAGE_UP", 92),
    ("PAGE_DOWN", 93),
    ("ESCAPE", 111),
    ("FORWARD_DEL", 112),
    ("MOVE_HOME", 122),
    ("MOVE_END", 123),
    ("VOLUME_MUTE", 164),
    ("APP_SWITCH", 187),
    ("SLEEP", 223),
    ("WAKEUP", 224),
];

pub fn key_code(name: &str) -> Option<u32> {
    KEYS.iter().find(|(k, _)| *k == name).map(|(_, code)| *code)
}

fn yes() -> bool {
    true
}
fn default_frame_age() -> u64 {
    DEFAULT_FRAME_AGE_MS
}
fn default_poll() -> u64 {
    500
}
fn default_timeout() -> u64 {
    15_000
}
fn default_backoff() -> u64 {
    1_000
}
fn default_delay() -> u64 {
    300
}
fn default_similarity() -> f64 {
    0.85
}
fn default_scale_tolerance() -> f64 {
    0.1
}
fn default_tap() -> u64 {
    50
}
fn default_long_press() -> u64 {
    800
}
fn default_swipe() -> u64 {
    300
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Flow {
    pub schema: u32,
    /// Counts saves in the studio; runs report it.
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub steps: Vec<Step>,
}

/// Caps every run stops at. `maxSteps` and `maxRuntimeMs` are required.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Limits {
    /// Steps played, counting repeats and loops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_steps: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_runtime_ms: Option<u64>,
    /// Oldest screenshot an action may rest on.
    #[serde(default = "default_frame_age")]
    pub max_frame_age_ms: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_steps: None, max_runtime_ms: None, max_frame_age_ms: DEFAULT_FRAME_AGE_MS }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum StepKind {
    /// Wait for text, then act on it.
    Act,
    /// Check that text is (or is no longer) on screen.
    Assert,
    /// Act without reading the screen.
    Action,
    /// Look for several things; the first found decides where to go.
    Branch,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Expect {
    #[default]
    Present,
    Absent,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Step {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    pub kind: StepKind,
    /// Where to read; missing is the whole screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roi: Option<Roi>,
    /// How to look: for text (as always), a picture, or one of the app's elements.
    #[serde(default, skip_serializing_if = "FindBy::is_text")]
    pub find: FindBy,
    /// The texts. With `uiNode` they are looked for by OCR when the element is not there.
    #[serde(default, rename = "match", skip_serializing_if = "Option::is_none")]
    pub matching: Option<MatchSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<TemplateSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<NodeSpec>,
    /// Assert steps only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<Expect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    /// Branch steps only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<BranchRule>,
    #[serde(default = "default_poll")]
    pub poll_ms: u64,
    /// How long one attempt keeps looking; 0 looks once.
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    /// Further attempts after a timeout.
    #[serde(default)]
    pub retries: u32,
    /// Wait before the first retry; doubled before each one after it.
    #[serde(default = "default_backoff")]
    pub backoff_ms: u64,
    /// Wait after the step, before the next one.
    #[serde(default = "default_delay")]
    pub delay_ms: u64,
    #[serde(default = "Transition::next")]
    pub on_success: Transition,
    #[serde(default = "Transition::fail")]
    pub on_timeout: Transition,
    #[serde(default = "Transition::fail")]
    pub on_error: Transition,
}

/// A rectangle as 0–1 of the screen.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Roi {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A position (0–1 of the screen) or an offset from a match (−1…1).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum MatchMode {
    /// Anywhere in a line.
    #[default]
    #[serde(alias = "substring")]
    Contains,
    /// Whole words.
    Exact,
    Regex,
    /// Close enough, forgiving what OCR confuses (0/O, 1/l/I).
    Fuzzy,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MatchSpec {
    /// Any of these matches.
    pub texts: Vec<String>,
    #[serde(default)]
    pub mode: MatchMode,
    #[serde(default)]
    pub case_sensitive: bool,
    /// Lowest OCR confidence accepted, where the engine reports one.
    #[serde(default)]
    pub min_confidence: f64,
    /// Fuzzy only: lowest similarity accepted.
    #[serde(default = "default_similarity")]
    pub min_similarity: f64,
}

/// What a step looks with.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum FindBy {
    /// Text, read from the picture (`match`).
    #[default]
    Ocr,
    /// A small picture (`template`).
    TemplateMatch,
    /// An element the Android app lists (`node`).
    UiNode,
}

impl FindBy {
    fn is_text(&self) -> bool {
        *self == FindBy::Ocr
    }
}

/// A picture to look for, cut from a phone's screen.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TemplateSpec {
    /// PNG, base64, without the `data:` part.
    pub image: String,
    /// The screen it was cut from, in pixels: other phones show it larger or smaller.
    pub screen_width: u32,
    pub screen_height: u32,
    /// Lowest likeness accepted (0–1).
    #[serde(default = "default_similarity")]
    pub min_similarity: f64,
    /// How much larger or smaller than expected it may be (0.1 is 10 %).
    #[serde(default = "default_scale_tolerance")]
    pub scale_tolerance: f64,
}

/// An element of the app: everything given has to fit.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct NodeSpec {
    pub text: String,
    /// What a screen reader says for it.
    pub content_desc: String,
    /// `package:id/name`, or only `name`.
    pub resource_id: String,
    /// For the text and the description; `fuzzy` is for OCR only.
    pub mode: MatchMode,
    pub case_sensitive: bool,
}

/// What a step or a rule looks for.
#[derive(Debug, Clone, Copy)]
pub struct Target<'a> {
    pub find: FindBy,
    pub matching: Option<&'a MatchSpec>,
    pub template: Option<&'a TemplateSpec>,
    pub node: Option<&'a NodeSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BranchRule {
    #[serde(default)]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roi: Option<Roi>,
    #[serde(default, skip_serializing_if = "FindBy::is_text")]
    pub find: FindBy,
    #[serde(default, rename = "match", skip_serializing_if = "Option::is_none")]
    pub matching: Option<MatchSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<TemplateSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<NodeSpec>,
    pub then: Transition,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum Action {
    /// Tap the matched text's center, moved by `offset`.
    TapMatch {
        #[serde(default)]
        offset: Point,
    },
    LongPressMatch {
        #[serde(default)]
        offset: Point,
        #[serde(default = "default_long_press")]
        duration_ms: u64,
    },
    Tap {
        point: Point,
        #[serde(default = "default_tap")]
        duration_ms: u64,
    },
    Swipe {
        from: Point,
        to: Point,
        #[serde(default = "default_swipe")]
        duration_ms: u64,
    },
    Text {
        value: String,
    },
    Key {
        key: String,
    },
    OpenApp {
        package_name: String,
        /// `.MainActivity` or `pkg/.Activity`, optionally with `am start` arguments.
        #[serde(default)]
        activity: String,
        /// Force-stop it first.
        #[serde(default)]
        restart: bool,
    },
    Wait {
        ms: u64,
    },
    /// Keep what was found under a name, for `{name}` in later steps: a
    /// pattern's first group, else the whole line or the element's text.
    /// Without a text to look for, all text of the area.
    SaveText {
        variable: String,
    },
    /// Keep a picture of the screen in the Files folder, under the phone's own folder of `Screenshots`, and send it
    /// to Discord when asked. Where Discord is, is a setting of ADBoard and never part of a macro.
    Screenshot {
        /// The file's name, with `{model}`, `{device}`, `{macro}`, `{step}`, `{date}`, `{ts}` and saved values. Empty
        /// is `DEFAULT_TAG`.
        #[serde(default)]
        tag: String,
        /// Folders inside the phone's own, with the same values.
        #[serde(default)]
        subfolder: String,
        /// Keep the picture this step has just looked at instead of taking another.
        #[serde(default = "yes")]
        reuse_frame: bool,
        #[serde(default)]
        send_to_discord: bool,
        #[serde(default)]
        discord_caption: String,
        /// This step sends at most one picture of a phone in this time.
        #[serde(default)]
        discord_cooldown_secs: u64,
        #[serde(default)]
        ignore_quiet_hours: bool,
    },
    None,
}

impl Action {
    /// Does it need the step's match to know where to touch?
    pub fn anchored(&self) -> bool {
        matches!(self, Action::TapMatch { .. } | Action::LongPressMatch { .. })
    }

    /// Does it send anything to the phone?
    pub fn touches_phone(&self) -> bool {
        !matches!(self, Action::Wait { .. } | Action::SaveText { .. } | Action::Screenshot { .. } | Action::None)
    }

    /// Does it need something to have been found?
    pub fn needs_match(&self) -> bool {
        self.anchored() || matches!(self, Action::SaveText { .. })
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Go {
    Next,
    Step,
    /// The run completed.
    End,
    /// The run is aborted.
    Fail,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Transition {
    pub go: Go,
    /// For `step`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
}

impl Transition {
    pub fn next() -> Self {
        Self { go: Go::Next, step_id: None }
    }
    pub fn end() -> Self {
        Self { go: Go::End, step_id: None }
    }
    pub fn fail() -> Self {
        Self { go: Go::Fail, step_id: None }
    }
    #[cfg(test)]
    pub fn step(id: &str) -> Self {
        Self { go: Go::Step, step_id: Some(id.into()) }
    }
}

impl Step {
    /// A step of `kind` with every default, as the JSON parser would give it.
    pub fn blank(id: &str, kind: StepKind) -> Self {
        Self {
            id: id.into(),
            label: String::new(),
            enabled: true,
            kind,
            roi: None,
            find: FindBy::Ocr,
            matching: None,
            template: None,
            node: None,
            expect: None,
            action: None,
            rules: Vec::new(),
            poll_ms: default_poll(),
            timeout_ms: default_timeout(),
            retries: 0,
            backoff_ms: default_backoff(),
            delay_ms: default_delay(),
            on_success: Transition::next(),
            on_timeout: Transition::fail(),
            on_error: Transition::fail(),
        }
    }
}

impl Step {
    pub fn target(&self) -> Target<'_> {
        Target { find: self.find, matching: self.matching.as_ref(), template: self.template.as_ref(), node: self.node.as_ref() }
    }

    /// Reads whatever text is in its area, without looking for any.
    pub fn reads_all(&self) -> bool {
        self.find == FindBy::Ocr && matches!(self.action, Some(Action::SaveText { .. })) && !self.matching.as_ref().is_some_and(MatchSpec::has_text)
    }
}

impl BranchRule {
    pub fn target(&self) -> Target<'_> {
        Target { find: self.find, matching: self.matching.as_ref(), template: self.template.as_ref(), node: self.node.as_ref() }
    }
}

impl Target<'_> {
    /// In words, for messages.
    pub fn name(&self) -> Option<String> {
        let texts = |m: &MatchSpec| m.texts.iter().filter(|t| !t.trim().is_empty()).map(|t| format!("“{t}”")).collect::<Vec<_>>().join(" or ");
        match self.find {
            FindBy::Ocr => self.matching.map(texts).filter(|t| !t.is_empty()),
            FindBy::TemplateMatch => Some("the picture".into()),
            FindBy::UiNode => self.node.and_then(|n| [&n.text, &n.content_desc, &n.resource_id].into_iter().find(|t| !t.trim().is_empty()).map(|t| format!("the element “{}”", t.trim()))),
        }
    }
}

impl TemplateSpec {
    pub fn blank() -> Self {
        Self { image: String::new(), screen_width: 0, screen_height: 0, min_similarity: default_similarity(), scale_tolerance: default_scale_tolerance() }
    }
}

impl MatchSpec {
    pub fn has_text(&self) -> bool {
        self.texts.iter().any(|t| !t.trim().is_empty())
    }

    pub fn new(texts: &[&str], mode: MatchMode) -> Self {
        Self { texts: texts.iter().map(|t| t.to_string()).collect(), mode, case_sensitive: false, min_confidence: 0.0, min_similarity: default_similarity() }
    }
}

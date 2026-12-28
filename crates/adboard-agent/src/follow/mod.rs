//! Leader and followers: one phone is driven by hand, and each follower gets the same input only when its own screen
//! shows what the leader's showed at that moment.
//!
//! The page drives the leader itself, over the usual input routes, so nothing is added to it. It then hands each step
//! here with a small picture of what was on screen when it was made. Every follower has its own queue position: it
//! waits for the picture, gets the step, and goes on to the next one. A follower whose screen never matches stops at
//! that step ("behind") until the person retries, sends it anyway, or skips it. The others are not held back.

use crate::flow::matching::Found;
use crate::flow::schema::{Point, TemplateSpec};
use crate::flow::template;
use crate::ocr::Area;
use adboard_protocol::{GestureStroke, NavActionType, NormalizedPoint};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

pub const DEFAULT_TIMEOUT_SECS: u32 = 15;
pub const DEFAULT_SIMILARITY: f64 = 0.8;
pub const MAX_FOLLOWERS: usize = 32;
/// A follower this many steps behind is dropped, so the queue stays bounded.
const MAX_QUEUED: usize = 200;
/// The pause between two looks at a follower's screen (the screenshot itself takes longer on a real phone).
const LOOK_EVERY: Duration = Duration::from_millis(250);
/// A follower keeps the leader's pace between two steps, within these.
const MIN_GAP: Duration = Duration::from_millis(300);
const MAX_GAP: Duration = Duration::from_millis(1500);
/// Without a step or a status request for this long the session ends.
const IDLE_END: Duration = Duration::from_secs(10 * 60);
const MAX_TEXT: usize = 300;

/// One input the leader got.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Action {
    Gesture { strokes: Vec<GestureStroke> },
    Nav { action: NavActionType },
    Text { text: String },
    Key {
        keycode: u32,
        #[serde(default)]
        metastate: u32,
    },
}

/// A picture of the leader's screen, and where a follower should show it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    /// PNG, base64, without the `data:` part.
    pub image: String,
    /// The size of the leader's picture it was cut from.
    pub screen_width: u32,
    pub screen_height: u32,
    pub roi: Area,
    /// Where in the picture the touch was (0–1), for a touch: the follower's touch moves with the picture.
    #[serde(default)]
    pub anchor: Option<Point>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepRequest {
    #[serde(flatten)]
    pub action: Action,
    /// Best first. The first one with something to recognise is used.
    #[serde(default)]
    pub references: Vec<Reference>,
}

struct Look {
    picture: TemplateSpec,
    area: Area,
    anchor: Option<Point>,
}

/// What a follower's screen is checked against before it gets the step.
enum Check {
    Picture(Look),
    /// The leader's screen was one flat colour: there is nothing to wait for.
    Blank,
    /// The page had no picture of the leader: the step cannot be checked, so the person decides.
    Missing,
}

struct Step {
    action: Action,
    check: Check,
    /// When it arrived, for the leader's pace.
    at: Instant,
}

/// What the engine needs from the phones.
pub trait Phones: Send + Sync {
    /// Where `picture` is in `area` of the phone's screen now, if it is there.
    fn look<'a>(&'a self, device_id: &'a str, area: Area, picture: &'a TemplateSpec) -> BoxFuture<'a, Result<Option<Found>, String>>;
    fn perform<'a>(&'a self, device_id: &'a str, action: &'a Action) -> BoxFuture<'a, Result<(), String>>;
    /// Whether the person who started following may still control this phone.
    fn allowed<'a>(&'a self, device_id: &'a str) -> BoxFuture<'a, bool>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FollowerState {
    /// Nothing left to do.
    InStep,
    /// Looking for the next step's picture.
    Waiting,
    Sending,
    /// Stopped at a step until the person says what to do.
    Behind,
    /// Gets nothing more.
    Dropped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Command {
    /// Look for the picture again.
    Retry,
    /// Send the step without the picture.
    Send,
    Skip,
    Remove,
}

struct Progress {
    /// Number of the next step, from 0.
    next: u64,
    state: FollowerState,
    reason: Option<String>,
    since: Instant,
    command: Option<Command>,
    /// Steps sent without a picture to check.
    unchecked: u64,
}

struct Follower {
    device_id: String,
    name: String,
    progress: Mutex<Progress>,
}

struct Queue {
    /// Number of `steps[0]`.
    first: u64,
    steps: VecDeque<Arc<Step>>,
    touched: Instant,
}

struct Session {
    id: String,
    owner: String,
    leader_id: String,
    leader_name: String,
    timeout: Duration,
    similarity: f64,
    queue: Mutex<Queue>,
    followers: Vec<Follower>,
    /// Bumped on a new step, a command and the end.
    changed: watch::Sender<u64>,
    ended: watch::Sender<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FollowerView {
    pub device_id: String,
    pub name: String,
    pub state: FollowerState,
    /// Steps it is finished with.
    pub done: u64,
    pub reason: Option<String>,
    pub waited_ms: u64,
    pub unchecked: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    pub id: String,
    pub leader_id: String,
    pub leader_name: String,
    pub steps: u64,
    pub timeout_secs: u64,
    pub similarity: f64,
    pub followers: Vec<FollowerView>,
}

#[derive(Debug, Clone)]
pub struct Start {
    pub owner: String,
    pub leader: (String, String),
    /// (id, name)
    pub followers: Vec<(String, String)>,
    pub timeout_secs: Option<u32>,
    pub similarity: Option<f64>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failed {
    /// No such session for this person.
    Unknown,
    Invalid(String),
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The running sessions, one per person.
#[derive(Default)]
pub struct Follows {
    sessions: Mutex<HashMap<String, Arc<Session>>>,
}

impl Follows {
    /// Start following. A person's earlier session ends.
    pub fn start(&self, start: Start, phones: Arc<dyn Phones>) -> Result<SessionView, Failed> {
        if start.followers.is_empty() {
            return Err(Failed::Invalid("Tick at least one phone to follow.".into()));
        }
        if start.followers.len() > MAX_FOLLOWERS {
            return Err(Failed::Invalid(format!("At most {MAX_FOLLOWERS} phones can follow.")));
        }
        if start.followers.iter().any(|(id, _)| *id == start.leader.0) {
            return Err(Failed::Invalid("The leader cannot follow itself.".into()));
        }
        let similarity = start.similarity.unwrap_or(DEFAULT_SIMILARITY);
        if !(0.5..=0.95).contains(&similarity) {
            return Err(Failed::Invalid("The match level is out of range.".into()));
        }
        let timeout = Duration::from_secs(u64::from(start.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS).clamp(3, 120)));
        let now = Instant::now();
        let followers = start
            .followers
            .into_iter()
            .map(|(device_id, name)| Follower {
                device_id,
                name,
                progress: Mutex::new(Progress { next: 0, state: FollowerState::InStep, reason: None, since: now, command: None, unchecked: 0 }),
            })
            .collect();
        let session = Arc::new(Session {
            id: format!("follow-{}", uuid::Uuid::new_v4().simple()),
            owner: start.owner.clone(),
            leader_id: start.leader.0,
            leader_name: start.leader.1,
            timeout,
            similarity,
            queue: Mutex::new(Queue { first: 0, steps: VecDeque::new(), touched: now }),
            followers,
            changed: watch::Sender::new(0),
            ended: watch::Sender::new(false),
        });
        let view = session.view();
        {
            let mut sessions = lock(&self.sessions);
            sessions.retain(|_, s| !*s.ended.borrow());
            for old in sessions.values().filter(|s| s.owner == start.owner) {
                old.end();
            }
            sessions.retain(|_, s| !*s.ended.borrow());
            sessions.insert(session.id.clone(), session.clone());
        }
        for index in 0..session.followers.len() {
            tokio::spawn(follow(session.clone(), index, phones.clone()));
        }
        tokio::spawn(end_when_idle(session));
        Ok(view)
    }

    fn of(&self, owner: &str, id: &str) -> Result<Arc<Session>, Failed> {
        lock(&self.sessions).get(id).filter(|s| s.owner == owner && !*s.ended.borrow()).cloned().ok_or(Failed::Unknown)
    }

    /// This person's session, if one is running.
    pub fn current(&self, owner: &str) -> Option<SessionView> {
        let session = lock(&self.sessions).values().find(|s| s.owner == owner && !*s.ended.borrow()).cloned()?;
        lock(&session.queue).touched = Instant::now();
        Some(session.view())
    }

    /// Every running session with whose it is.
    pub fn sessions(&self) -> Vec<(String, SessionView)> {
        let mut out: Vec<(String, SessionView)> = lock(&self.sessions).values().filter(|s| !*s.ended.borrow()).map(|s| (s.owner.clone(), s.view())).collect();
        out.sort_by(|a, b| a.1.id.cmp(&b.1.id));
        out
    }

    /// The id of this person's session when `device_id` leads it. Unlike [`Follows::current`] this is not a sign of
    /// life from the person.
    pub fn leading(&self, owner: &str, device_id: &str) -> Option<String> {
        lock(&self.sessions).values().find(|s| s.owner == owner && s.leader_id == device_id && !*s.ended.borrow()).map(|s| s.id.clone())
    }

    pub fn leader(&self, owner: &str, id: &str) -> Result<String, Failed> {
        Ok(self.of(owner, id)?.leader_id.clone())
    }

    /// Queue one step for every follower. Returns its number, from 1.
    pub fn step(&self, owner: &str, id: &str, request: StepRequest) -> Result<u64, Failed> {
        let session = self.of(owner, id)?;
        validate(&request.action)?;
        let check = choose(&request.references, session.similarity)?;
        let step = Arc::new(Step { action: request.action, check, at: Instant::now() });
        let number = {
            let mut queue = lock(&session.queue);
            queue.touched = step.at;
            queue.steps.push_back(step);
            while queue.steps.len() > MAX_QUEUED {
                queue.steps.pop_front();
                queue.first += 1;
            }
            queue.first + queue.steps.len() as u64
        };
        let first = lock(&session.queue).first;
        for follower in &session.followers {
            let mut progress = lock(&follower.progress);
            if progress.next < first && progress.state != FollowerState::Dropped {
                progress.state = FollowerState::Dropped;
                progress.reason = Some(format!("more than {MAX_QUEUED} steps behind"));
            }
        }
        session.bump();
        Ok(number)
    }

    pub fn command(&self, owner: &str, id: &str, device_id: &str, command: Command) -> Result<SessionView, Failed> {
        let session = self.of(owner, id)?;
        let follower = session.followers.iter().find(|f| f.device_id == device_id).ok_or(Failed::Unknown)?;
        {
            let mut progress = lock(&follower.progress);
            match command {
                Command::Remove => {
                    progress.state = FollowerState::Dropped;
                    progress.reason = Some("removed".into());
                }
                _ if !matches!(progress.state, FollowerState::Waiting | FollowerState::Behind) => {
                    return Err(Failed::Invalid("This phone is not waiting at a step.".into()));
                }
                _ => progress.command = Some(command),
            }
        }
        session.bump();
        Ok(session.view())
    }

    pub fn stop(&self, owner: &str, id: &str) -> Result<(), Failed> {
        self.of(owner, id)?.end();
        lock(&self.sessions).remove(id);
        Ok(())
    }
}

impl Session {
    fn bump(&self) {
        self.changed.send_modify(|n| *n += 1);
    }

    fn end(&self) {
        self.ended.send_replace(true);
        self.bump();
    }

    fn view(&self) -> SessionView {
        let steps = {
            let queue = lock(&self.queue);
            queue.first + queue.steps.len() as u64
        };
        let followers = self
            .followers
            .iter()
            .map(|f| {
                let p = lock(&f.progress);
                FollowerView {
                    device_id: f.device_id.clone(),
                    name: f.name.clone(),
                    state: p.state,
                    done: p.next,
                    reason: p.reason.clone(),
                    waited_ms: if matches!(p.state, FollowerState::Waiting | FollowerState::Behind) { p.since.elapsed().as_millis() as u64 } else { 0 },
                    unchecked: p.unchecked,
                }
            })
            .collect();
        SessionView {
            id: self.id.clone(),
            leader_id: self.leader_id.clone(),
            leader_name: self.leader_name.clone(),
            steps,
            timeout_secs: self.timeout.as_secs(),
            similarity: self.similarity,
            followers,
        }
    }

    fn step(&self, number: u64) -> Option<Arc<Step>> {
        let queue = lock(&self.queue);
        number.checked_sub(queue.first).and_then(|i| queue.steps.get(i as usize)).cloned()
    }
}

fn validate(action: &Action) -> Result<(), Failed> {
    match action {
        Action::Gesture { strokes } => crate::gesture::validate(strokes).map_err(Failed::Invalid),
        Action::Text { text } if text.is_empty() || text.len() > MAX_TEXT => Err(Failed::Invalid(format!("text must be 1 to {MAX_TEXT} bytes"))),
        _ => Ok(()),
    }
}

/// The first reference with something to recognise. All of them flat: nothing to wait for.
fn choose(references: &[Reference], similarity: f64) -> Result<Check, Failed> {
    if references.is_empty() {
        return Ok(Check::Missing);
    }
    if references.len() > 4 {
        return Err(Failed::Invalid("too many pictures for one step".into()));
    }
    for reference in references {
        if !(1..=10_000).contains(&reference.screen_width) || !(1..=10_000).contains(&reference.screen_height) {
            return Err(Failed::Invalid("the picture's screen size is out of range".into()));
        }
        let area = reference.roi.clamped().ok_or_else(|| Failed::Invalid("the area to look in is empty".into()))?;
        let picture = TemplateSpec {
            image: reference.image.clone(),
            screen_width: reference.screen_width,
            screen_height: reference.screen_height,
            min_similarity: similarity,
            ..TemplateSpec::blank()
        };
        if template::decode(&picture).is_ok() {
            let anchor = reference.anchor.filter(|a| (0.0..=1.0).contains(&a.x) && (0.0..=1.0).contains(&a.y));
            return Ok(Check::Picture(Look { picture, area, anchor }));
        }
    }
    Ok(Check::Blank)
}

/// The step's action, with a touch moved to where the follower shows the picture.
fn aimed(action: &Action, anchor: Option<Point>, found: Option<&Found>) -> Action {
    let (Action::Gesture { strokes }, Some(anchor), Some(found)) = (action, anchor, found) else {
        return action.clone();
    };
    let Some(&touch) = strokes.first().and_then(|s| s.points.first()) else {
        return action.clone();
    };
    let (dx, dy) = (found.area.x + anchor.x * found.area.width - touch.x, found.area.y + anchor.y * found.area.height - touch.y);
    let mut strokes = strokes.clone();
    for point in strokes.iter_mut().flat_map(|s| s.points.iter_mut()) {
        *point = NormalizedPoint { x: (point.x + dx).clamp(0.0, 1.0), y: (point.y + dy).clamp(0.0, 1.0) };
    }
    Action::Gesture { strokes }
}

enum Waited {
    /// Send it; `Some` where the picture was found.
    Go(Option<Found>),
    Skip,
    Behind(String),
    Stop,
}

/// Take the command for this follower, or notice it was removed or the session ended.
fn told(session: &Session, follower: &Follower) -> Option<Option<Command>> {
    if *session.ended.borrow() {
        return None;
    }
    let mut progress = lock(&follower.progress);
    if progress.state == FollowerState::Dropped {
        return None;
    }
    Some(progress.command.take())
}

/// Look for the step's picture until it is there, the time is up, or the person says otherwise.
async fn wait_for(session: &Session, follower: &Follower, step: &Step, phones: &dyn Phones, changed: &mut watch::Receiver<u64>) -> Waited {
    let mut deadline = Instant::now() + session.timeout;
    let mut next_look = Instant::now();
    let mut trouble: Option<String> = None;
    loop {
        changed.borrow_and_update();
        match told(session, follower) {
            None => return Waited::Stop,
            Some(Some(Command::Send)) => return Waited::Go(None),
            Some(Some(Command::Skip)) => return Waited::Skip,
            Some(Some(Command::Retry)) => deadline = Instant::now() + session.timeout,
            Some(_) => {}
        }
        let look = match &step.check {
            Check::Picture(look) => look,
            Check::Blank => return Waited::Go(None),
            Check::Missing => return Waited::Behind("there was no picture of the leader's screen to compare".into()),
        };
        if Instant::now() >= next_look {
            // A command or the end does not wait for a slow screenshot.
            let looking = phones.look(&follower.device_id, look.area, &look.picture);
            tokio::pin!(looking);
            let seen = loop {
                tokio::select! {
                    seen = &mut looking => break Some(seen),
                    _ = changed.changed() => {
                        let interrupted = *session.ended.borrow() || {
                            let p = lock(&follower.progress);
                            p.state == FollowerState::Dropped || p.command.is_some()
                        };
                        if interrupted {
                            break None;
                        }
                    }
                }
            };
            match seen {
                None => continue,
                Some(Ok(Some(found))) => return Waited::Go(Some(found)),
                Some(Ok(None)) => trouble = None,
                Some(Err(error)) => trouble = Some(error),
            }
            next_look = Instant::now() + LOOK_EVERY;
        }
        if Instant::now() >= deadline {
            return Waited::Behind(trouble.unwrap_or_else(|| "its screen did not match".into()));
        }
        tokio::select! {
            _ = tokio::time::sleep_until(next_look.min(deadline)) => {}
            _ = changed.changed() => {}
        }
    }
}

/// One follower's work, step after step, until the session ends or it is dropped.
async fn follow(session: Arc<Session>, index: usize, phones: Arc<dyn Phones>) {
    let follower = &session.followers[index];
    let mut changed = session.changed.subscribe();
    // When the last step was sent, and when the leader had made it.
    let mut last: Option<(Instant, Instant)> = None;
    // "Send anyway" after a phone refused a step: no second look.
    let mut unchecked_next = false;
    let set = |state: FollowerState, reason: Option<String>| {
        let mut p = lock(&follower.progress);
        if p.state != FollowerState::Dropped {
            p.state = state;
            p.reason = reason;
            p.since = Instant::now();
        }
    };
    loop {
        changed.borrow_and_update();
        if told(&session, follower).is_none() {
            return;
        }
        let number = lock(&follower.progress).next;
        let Some(step) = session.step(number) else {
            set(FollowerState::InStep, None);
            if changed.changed().await.is_err() {
                return;
            }
            continue;
        };
        set(FollowerState::Waiting, None);
        if let Some((sent, led)) = last {
            let gap = step.at.saturating_duration_since(led).clamp(MIN_GAP, MAX_GAP);
            tokio::time::sleep_until(sent + gap).await;
        }
        let waited = if std::mem::take(&mut unchecked_next) { Waited::Go(None) } else { wait_for(&session, follower, &step, phones.as_ref(), &mut changed).await };
        let found = match waited {
            Waited::Stop => return,
            Waited::Go(found) => found,
            Waited::Skip => {
                lock(&follower.progress).next += 1;
                continue;
            }
            Waited::Behind(reason) => {
                set(FollowerState::Behind, Some(reason));
                match command(&session, follower, &mut changed).await {
                    None => return,
                    Some(Command::Send) => None,
                    Some(Command::Skip) => {
                        lock(&follower.progress).next += 1;
                        continue;
                    }
                    // Retry: the same step again, with a fresh time limit.
                    Some(_) => continue,
                }
            }
        };
        if !phones.allowed(&follower.device_id).await {
            set(FollowerState::Dropped, Some("you may no longer control this phone".into()));
            return;
        }
        {
            // A command given while the picture was being found is for this step, not for the next one.
            let mut p = lock(&follower.progress);
            if p.state == FollowerState::Dropped {
                return;
            }
            p.state = FollowerState::Sending;
            p.reason = None;
            p.command = None;
        }
        let anchor = match &step.check {
            Check::Picture(look) => look.anchor,
            _ => None,
        };
        let action = aimed(&step.action, anchor, found.as_ref());
        match phones.perform(&follower.device_id, &action).await {
            Ok(()) => {
                let mut p = lock(&follower.progress);
                p.next += 1;
                p.unchecked += u64::from(found.is_none());
                drop(p);
                last = Some((Instant::now(), step.at));
            }
            Err(error) => {
                // The step may have reached the phone in part: the person decides, nothing is repeated by itself.
                set(FollowerState::Behind, Some(format!("the phone did not take it: {error}")));
                match command(&session, follower, &mut changed).await {
                    None => return,
                    Some(Command::Skip) => lock(&follower.progress).next += 1,
                    Some(Command::Send) => unchecked_next = true,
                    Some(_) => {}
                }
            }
        }
    }
}

/// Wait at a step for the person. `None`: ended or removed.
async fn command(session: &Session, follower: &Follower, changed: &mut watch::Receiver<u64>) -> Option<Command> {
    loop {
        changed.borrow_and_update();
        if let Some(command) = told(session, follower)? {
            return Some(command);
        }
        changed.changed().await.ok()?;
    }
}

async fn end_when_idle(session: Arc<Session>) {
    let mut ended = session.ended.subscribe();
    loop {
        let until = lock(&session.queue).touched + IDLE_END;
        tokio::select! {
            _ = tokio::time::sleep_until(until) => {
                if lock(&session.queue).touched.elapsed() >= IDLE_END {
                    session.end();
                    return;
                }
            }
            _ = ended.wait_for(|e| *e) => return,
        }
    }
}

#[cfg(test)]
mod tests;

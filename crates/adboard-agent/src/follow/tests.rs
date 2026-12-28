use super::*;
use crate::ocr::RgbImage;
use std::collections::HashSet;

/// Followers whose screens are just the set of pictures they show now.
#[derive(Default)]
struct Fleet {
    shown: Mutex<HashSet<(String, String)>>,
    got: Mutex<Vec<(String, Action)>>,
    broken: Mutex<HashSet<String>>,
    barred: Mutex<HashSet<String>>,
    /// Where a found picture is, when it is not in the middle of the area.
    at: Mutex<Option<Area>>,
}

impl Fleet {
    fn show(&self, device: &str, picture: &Reference) {
        lock(&self.shown).insert((device.into(), picture.image.clone()));
    }

    fn got(&self, device: &str) -> Vec<Action> {
        lock(&self.got).iter().filter(|(d, _)| d == device).map(|(_, a)| a.clone()).collect()
    }
}

impl Phones for Fleet {
    fn look<'a>(&'a self, device_id: &'a str, area: Area, picture: &'a TemplateSpec) -> BoxFuture<'a, Result<Option<Found>, String>> {
        Box::pin(async move {
            let there = lock(&self.shown).contains(&(device_id.to_string(), picture.image.clone()));
            let area = lock(&self.at).unwrap_or(area);
            Ok(there.then(|| Found { text: String::new(), value: String::new(), similarity: 1.0, confidence: None, area, line: 0 }))
        })
    }

    fn perform<'a>(&'a self, device_id: &'a str, action: &'a Action) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            if lock(&self.broken).contains(device_id) {
                return Err("touch failed".into());
            }
            lock(&self.got).push((device_id.into(), action.clone()));
            Ok(())
        })
    }

    fn allowed<'a>(&'a self, device_id: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move { !lock(&self.barred).contains(device_id) })
    }
}

/// A picture with something to recognise; `seed` 0 is one flat colour.
fn picture(seed: u32) -> Reference {
    let (width, height) = (32u32, 32u32);
    let pixels: Vec<u8> = (0..width * height * 3).map(|i| if seed == 0 { 9 } else { ((i * (seed * 2 + 37) + i / 7 * 91) % 251) as u8 }).collect();
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&RgbImage { width, height, pixels }.pixels).unwrap();
    writer.finish().unwrap();
    use base64::Engine as _;
    Reference {
        image: base64::engine::general_purpose::STANDARD.encode(png),
        screen_width: 400,
        screen_height: 800,
        roi: Area { x: 0.3, y: 0.3, width: 0.4, height: 0.4 },
        anchor: None,
    }
}

fn tap(x: f64) -> Action {
    Action::Gesture { strokes: vec![GestureStroke { pointer: 0, start_ms: 0, duration_ms: 50, points: vec![NormalizedPoint { x, y: 0.5 }] }] }
}

fn x_of(action: &Action) -> f64 {
    match action {
        Action::Gesture { strokes } => strokes[0].points[0].x,
        other => panic!("not a touch: {other:?}"),
    }
}

fn step(x: f64, references: Vec<Reference>) -> StepRequest {
    StepRequest { action: tap(x), references }
}

fn begin(follows: &Follows, fleet: &Arc<Fleet>, followers: &[&str]) -> String {
    let start = Start {
        owner: "me".into(),
        leader: ("lead".into(), "Leader".into()),
        followers: followers.iter().map(|id| (id.to_string(), id.to_uppercase())).collect(),
        timeout_secs: Some(10),
        similarity: None,
    };
    follows.start(start, fleet.clone()).unwrap().id
}

async fn pass(seconds: u64) {
    tokio::time::sleep(Duration::from_secs(seconds)).await;
}

fn follower(follows: &Follows, device: &str) -> FollowerView {
    follows.current("me").unwrap().followers.into_iter().find(|f| f.device_id == device).unwrap()
}

#[tokio::test(start_paused = true)]
async fn each_follower_gets_a_step_only_when_its_screen_shows_the_picture() {
    let (follows, fleet) = (Follows::default(), Arc::new(Fleet::default()));
    let id = begin(&follows, &fleet, &["a", "b"]);
    let (menu, level) = (picture(1), picture(2));
    fleet.show("a", &menu);
    assert_eq!(follows.step("me", &id, step(0.1, vec![menu.clone()])), Ok(1));
    assert_eq!(follows.step("me", &id, step(0.2, vec![level.clone()])), Ok(2));
    pass(2).await;
    assert_eq!(fleet.got("a").len(), 1, "the second screen has not appeared yet");
    assert!(fleet.got("b").is_empty());
    assert_eq!(follower(&follows, "a").state, FollowerState::Waiting);

    fleet.show("a", &level);
    fleet.show("b", &menu);
    pass(2).await;
    assert_eq!(fleet.got("a").iter().map(x_of).collect::<Vec<_>>(), [0.1, 0.2]);
    assert_eq!(fleet.got("b").len(), 1);
    assert_eq!(follower(&follows, "a").state, FollowerState::InStep);
    assert_eq!(follower(&follows, "a").done, 2);
}

#[tokio::test(start_paused = true)]
async fn a_follower_that_falls_behind_waits_for_the_person() {
    let (follows, fleet) = (Follows::default(), Arc::new(Fleet::default()));
    let id = begin(&follows, &fleet, &["a"]);
    for (i, x) in [0.1, 0.2, 0.3, 0.4].into_iter().enumerate() {
        follows.step("me", &id, step(x, vec![picture(i as u32 + 1)])).unwrap();
    }
    pass(11).await;
    let behind = follower(&follows, "a");
    assert_eq!((behind.state, behind.done), (FollowerState::Behind, 0));
    assert_eq!(behind.reason.as_deref(), Some("its screen did not match"));
    assert!(fleet.got("a").is_empty(), "nothing is sent on a screen that does not match");

    // Send it anyway: that step only, the next one is checked again.
    follows.command("me", &id, "a", Command::Send).unwrap();
    pass(2).await;
    assert_eq!(fleet.got("a").iter().map(x_of).collect::<Vec<_>>(), [0.1]);
    assert_eq!(follower(&follows, "a").unchecked, 1);

    // Skip the second while it is still being looked for.
    assert_eq!(follower(&follows, "a").state, FollowerState::Waiting);
    follows.command("me", &id, "a", Command::Skip).unwrap();
    pass(11).await;
    assert_eq!(follower(&follows, "a").done, 2);

    // Retry looks again, and the screen is right this time.
    assert_eq!(follower(&follows, "a").state, FollowerState::Behind);
    fleet.show("a", &picture(3));
    follows.command("me", &id, "a", Command::Retry).unwrap();
    pass(2).await;
    assert_eq!(fleet.got("a").iter().map(x_of).collect::<Vec<_>>(), [0.1, 0.3]);
}

#[tokio::test(start_paused = true)]
async fn a_touch_moves_to_where_the_follower_shows_the_picture() {
    let (follows, fleet) = (Follows::default(), Arc::new(Fleet::default()));
    let id = begin(&follows, &fleet, &["a"]);
    let mut button = picture(1);
    button.anchor = Some(Point { x: 0.5, y: 0.5 });
    fleet.show("a", &button);
    *lock(&fleet.at) = Some(Area { x: 0.6, y: 0.4, width: 0.2, height: 0.2 });
    follows.step("me", &id, step(0.5, vec![button])).unwrap();
    pass(1).await;
    assert!((x_of(&fleet.got("a")[0]) - 0.7).abs() < 1e-9);
}

#[tokio::test(start_paused = true)]
async fn a_flat_screen_is_passed_over_for_the_next_picture_or_none() {
    let (follows, fleet) = (Follows::default(), Arc::new(Fleet::default()));
    let id = begin(&follows, &fleet, &["a"]);
    let wider = picture(5);
    follows.step("me", &id, step(0.1, vec![picture(0), wider.clone()])).unwrap();
    pass(1).await;
    assert!(fleet.got("a").is_empty(), "the wider picture is waited for");
    fleet.show("a", &wider);
    pass(1).await;
    assert_eq!(fleet.got("a").len(), 1);

    // Nothing to recognise anywhere: sent at the leader's pace, and counted as unchecked.
    follows.step("me", &id, step(0.2, vec![picture(0)])).unwrap();
    pass(2).await;
    assert_eq!(fleet.got("a").len(), 2);
    assert_eq!(follower(&follows, "a").unchecked, 1);
}

#[tokio::test(start_paused = true)]
async fn a_step_without_any_picture_is_held_for_the_person() {
    let (follows, fleet) = (Follows::default(), Arc::new(Fleet::default()));
    let id = begin(&follows, &fleet, &["a"]);
    follows.step("me", &id, step(0.1, Vec::new())).unwrap();
    pass(1).await;
    let held = follower(&follows, "a");
    assert_eq!(held.state, FollowerState::Behind);
    assert_eq!(held.reason.as_deref(), Some("there was no picture of the leader's screen to compare"));
    assert!(fleet.got("a").is_empty());
    follows.command("me", &id, "a", Command::Send).unwrap();
    pass(1).await;
    assert_eq!(fleet.got("a").len(), 1);
    assert_eq!(follower(&follows, "a").unchecked, 1);
}

#[tokio::test(start_paused = true)]
async fn a_refused_touch_a_lost_right_and_a_removal_end_the_sending() {
    let (follows, fleet) = (Follows::default(), Arc::new(Fleet::default()));
    let id = begin(&follows, &fleet, &["a", "b", "c"]);
    let screen = picture(1);
    for device in ["a", "b", "c"] {
        fleet.show(device, &screen);
    }
    lock(&fleet.broken).insert("a".into());
    lock(&fleet.barred).insert("b".into());
    follows.command("me", &id, "c", Command::Remove).unwrap();
    follows.step("me", &id, step(0.1, vec![screen])).unwrap();
    pass(2).await;
    assert_eq!(follower(&follows, "a").state, FollowerState::Behind);
    assert_eq!(follower(&follows, "a").reason.as_deref(), Some("the phone did not take it: touch failed"));
    assert_eq!(follower(&follows, "b").state, FollowerState::Dropped);
    assert_eq!(follower(&follows, "c").state, FollowerState::Dropped);
    assert!(lock(&fleet.got).is_empty());

    // The phone takes input again: "send anyway" sends without another look at the screen.
    lock(&fleet.broken).clear();
    lock(&fleet.shown).clear();
    follows.command("me", &id, "a", Command::Send).unwrap();
    pass(1).await;
    assert_eq!(fleet.got("a").len(), 1);
}

#[tokio::test(start_paused = true)]
async fn only_the_person_who_started_it_can_use_a_session() {
    let (follows, fleet) = (Follows::default(), Arc::new(Fleet::default()));
    let id = begin(&follows, &fleet, &["a"]);
    assert_eq!(follows.step("someone else", &id, step(0.1, vec![picture(0)])), Err(Failed::Unknown));
    assert_eq!(follows.stop("someone else", &id), Err(Failed::Unknown));
    assert!(follows.current("someone else").is_none());
    assert!(matches!(follows.command("me", &id, "a", Command::Skip), Err(Failed::Invalid(_))), "nothing is waiting");

    // A second start replaces the first, and an unused session ends.
    let second = begin(&follows, &fleet, &["a"]);
    assert_eq!(follows.step("me", &id, step(0.1, vec![picture(0)])), Err(Failed::Unknown));
    follows.step("me", &second, step(0.1, vec![picture(0)])).unwrap();
    pass(2).await;
    assert_eq!(fleet.got("a").len(), 1);
    pass(IDLE_END.as_secs() + 5).await;
    assert!(follows.current("me").is_none());
}

#[tokio::test(start_paused = true)]
async fn bad_requests_are_refused() {
    let (follows, fleet) = (Follows::default(), Arc::new(Fleet::default()));
    let start = |followers: &[&str], similarity| Start {
        owner: "me".into(),
        leader: ("lead".into(), "Leader".into()),
        followers: followers.iter().map(|id| (id.to_string(), id.to_string())).collect(),
        timeout_secs: None,
        similarity,
    };
    for bad in [start(&[], None), start(&["lead"], None), start(&["a"], Some(0.2))] {
        assert!(matches!(follows.start(bad, fleet.clone()), Err(Failed::Invalid(_))));
    }
    let id = begin(&follows, &fleet, &["a"]);
    let empty = StepRequest { action: Action::Text { text: String::new() }, references: Vec::new() };
    assert!(matches!(follows.step("me", &id, empty), Err(Failed::Invalid(_))));
    let none = StepRequest { action: Action::Gesture { strokes: Vec::new() }, references: Vec::new() };
    assert!(matches!(follows.step("me", &id, none), Err(Failed::Invalid(_))));
    let mut wild = picture(1);
    wild.screen_width = 0;
    assert!(matches!(follows.step("me", &id, step(0.1, vec![wild])), Err(Failed::Invalid(_))));
}

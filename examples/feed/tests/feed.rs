//! The feed headless, through the real `effect-js` thread and real host functions: stories
//! fetched off-thread, a virtualized list, enter/exit motion, `Live` values that move without
//! commits, the Kit topic list with its search field, failure and retry, and the live feed (a host stream).

use std::time::Duration;

use effect_rune_js::testing::Harness;
use feed::{Backend, NEWEST, State, story, view};

fn start_with(backend: &Backend) -> Harness<State> {
    Harness::start_with(
        feed::script(),
        feed::options(backend),
        State::new(),
        view,
        |s| &mut s.fx,
        (900.0, 640.0),
    )
}

/// A started feed whose first page has arrived.
fn loaded() -> (Harness<State>, Backend) {
    let backend = Backend::new(Duration::from_millis(30));
    let mut h = start_with(&backend);
    h.until("the first page", |h| h.text_of("count") == "20 stories");
    (h, backend)
}

fn title(id: u64) -> String {
    story(id).title
}

#[test]
fn the_first_page_comes_from_the_host_function() {
    // Long enough that a loaded machine (a parallel `cargo test --workspace`) still sees the
    // loading state before the page lands; 200 ms was not.
    let backend = Backend::new(Duration::from_millis(1000));
    let mut h = start_with(&backend);
    h.until("the loading state", |h| h.text_of("count") == "Loading…");
    // The host call runs on its own thread: the JS thread keeps committing meanwhile.
    assert!(h.element("loading").is_some(), "the loading dot shows");
    h.until("the first page", |h| h.text_of("count") == "20 stories");
    assert!(h.has_text(&title(NEWEST)));
    assert!(
        h.element("loading").is_none(),
        "the dot is gone once loaded"
    );
    h.shutdown();
}

#[test]
fn a_live_value_moves_the_loading_dot_without_commits() {
    let backend = Backend::new(Duration::from_millis(1500));
    let mut h = start_with(&backend);
    h.until("the loading dot", |h| h.element("loading").is_some());
    h.settle(Duration::from_millis(100));
    let seq = h.last_seq();
    let mut seen = Vec::new();
    for _ in 0..12 {
        h.settle(Duration::from_millis(40));
        seen.push(h.element("loading").expect("still loading").opacity);
    }
    assert_eq!(h.last_seq(), seq, "no commit while the dot pulses");
    let (lo, hi) = seen
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), &o| (lo.min(o), hi.max(o)));
    assert!(hi - lo > 0.1, "the opacity moved: {seen:?}");
    assert!(lo >= 0.2 && hi <= 1.0, "within the pulse's range: {seen:?}");
    h.shutdown();
}

#[test]
fn the_story_list_builds_only_rows_in_view_and_scrolls() {
    let (mut h, _b) = loaded();
    // Rune mounts the viewport and two viewports either side (at least 32 rows): 100 rows of
    // 56 points leave most of the list unbuilt.
    for n in [40, 60, 80, 100] {
        h.press("more");
        let want = format!("{n} stories");
        h.until(&want, |h| h.text_of("count") == want);
    }
    h.frames(20, 0.016);
    let built = |h: &Harness<State>| h.keys().iter().filter(|k| k.starts_with("story-")).count();
    assert!(built(&h) < 70, "{} of 100 rows built", built(&h));
    let last = NEWEST - 99;
    assert!(h.element(&format!("story-{NEWEST}")).is_some());
    assert!(
        h.element(&format!("story-{last}")).is_none(),
        "row 100 is not built"
    );
    for _ in 0..40 {
        h.wheel("stories", -400.0);
    }
    h.frames(20, 0.016);
    assert!(
        h.element(&format!("story-{last}")).is_some(),
        "scrolled to row 100"
    );
    assert!(
        h.element(&format!("story-{NEWEST}")).is_none(),
        "row 1 is no longer built"
    );
    h.shutdown();
}

#[test]
fn hiding_a_story_plays_its_exit_and_votes_update_in_place() {
    let (mut h, _b) = loaded();
    h.press(&format!("vote-{NEWEST}"));
    let want = format!("▲ {}", story(NEWEST).score + 1);
    h.until("the vote", |h| h.text_of(&format!("vote-{NEWEST}")) == want);

    let key = format!("story-{NEWEST}");
    h.press(&format!("dismiss-{NEWEST}"));
    h.until("the row leaving", |h| h.element(&key).is_none());
    assert!(h.exiting(&key), "the row fades out instead of vanishing");
    assert_eq!(h.text_of("count"), "19 stories");
    h.frames(60, 0.016);
    assert!(!h.exiting(&key), "and is gone once the fade ends");
    h.shutdown();
}

#[test]
fn picking_and_searching_topics_in_the_kit_list() {
    let (mut h, _b) = loaded();
    // Rows of the Kit list are keyed `item{i}`; topic 1 is Rust.
    h.press("item1");
    h.until("the Rust page", |h| {
        h.text_of("heading") == "Rust" && h.text_of("count") == "20 stories"
    });
    let first = feed::page(Some("Rust"), 0)[0].id;
    assert!(h.has_text(&title(first)));
    assert!(!h.has_text(&title(NEWEST)), "{NEWEST} is not a Rust story");

    // The search field filters the rows; the Model holds its text.
    // Kit keys the list's search field `input`.
    h.press("input");
    assert!(h.focus_within("topics"));
    h.type_text("gra");
    h.until("the filtered list", |h| {
        h.field("topics").as_deref() == Some("gra") && !h.has_text("Effect")
    });
    assert!(h.has_text("Graphics"));
    h.press("item0");
    h.until("the Graphics page", |h| h.text_of("heading") == "Graphics");
    h.shutdown();
}

#[test]
fn a_failed_fetch_shows_an_error_and_retry_recovers() {
    let (mut h, backend) = loaded();
    backend.set_offline(true);
    h.press("more");
    h.until("the error", |h| h.shows("offline"));
    assert_eq!(h.text_of("count"), "20 stories", "the stories stay");
    backend.set_offline(false);
    h.press("retry");
    h.until("the error clearing", |h| {
        !h.shows("offline") && h.text_of("count") == "20 stories"
    });
    h.shutdown();
}

#[test]
fn the_live_feed_prepends_pushed_stories_and_switching_it_off_stops_the_rust_side() {
    let backend = Backend::new(Duration::from_millis(30)).publish_every(Duration::from_millis(150));
    let mut h = start_with(&backend);
    h.until("the first page", |h| h.text_of("count") == "20 stories");
    h.press("live");
    let key = format!("story-{}", NEWEST + 1);
    h.until("a pushed story", |h| h.element(&key).is_some());
    assert_eq!(backend.live_streams(), 1);
    // The new row slides in: its first frames are offset or faded.
    let e = h.element(&key).unwrap();
    assert!(
        e.opacity < 1.0 || e.rect != e.target,
        "the new row is still entering: {e:?}"
    );
    h.until("a second pushed story", |h| {
        h.element(&format!("story-{}", NEWEST + 2)).is_some()
    });
    // Off: the subscription's scope closes the host stream, and the producer returns.
    h.press("live");
    h.until("the producer stopping", |_| backend.live_streams() == 0);
    let count = h.text_of("count");
    h.frames(30, 0.016);
    std::thread::sleep(Duration::from_millis(400));
    h.frames(5, 0.016);
    assert_eq!(h.text_of("count"), count, "nothing arrives once it is off");
    h.shutdown();
}

#[test]
fn the_live_feed_failing_shows_its_typed_error() {
    let backend = Backend::new(Duration::from_millis(30)).publish_every(Duration::from_millis(50));
    let mut h = start_with(&backend);
    h.until("the first page", |h| h.text_of("count") == "20 stories");
    backend.set_offline(true);
    h.press("live");
    h.until("the feed's error", |h| h.shows("the live feed dropped"));
    h.until("the producer stopping", |_| backend.live_streams() == 0);
    h.shutdown();
}

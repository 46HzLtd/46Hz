//! Loop cadence under a paused Tokio clock (`start_paused` + `advance`): each
//! daemon ticks immediately and then at its own interval, keeps ticking through
//! storage errors and panics, and stops promptly on shutdown.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use hz_core::events::{EventBus, HzEvent};
use hz_scheduler::{Clock, ManualClock, Scheduler, SchedulerHandles, SchedulerIntervals};
use tokio::sync::watch;
use tokio::time::{Instant, advance};

const DISPATCH: Duration = Duration::from_secs(15);

fn spawn_on(double: &Arc<TestStorage>, shutdown: watch::Receiver<bool>) -> SchedulerHandles {
    let scheduler = Scheduler::new(double.clone(), settings(), EventBus::default())
        .with_clock(Arc::new(ManualClock::new(t0())) as Arc<dyn Clock>);
    assert_eq!(scheduler.intervals(), SchedulerIntervals::default());
    scheduler.spawn(shutdown)
}

/// Advances the paused clock in dispatch-sized steps until `total` elapsed.
async fn step(total: Duration) {
    let mut left = total;
    while !left.is_zero() {
        let by = left.min(DISPATCH);
        advance(by).await;
        settle().await;
        left -= by;
    }
}

fn calls(take: usize, expire: usize, purge: usize) -> Calls {
    Calls {
        take_letters: take,
        take_replies: take,
        expire,
        purge,
    }
}

#[tokio::test(start_paused = true)]
async fn each_daemon_ticks_at_its_interval() {
    let double = TestStorage::detached(Mode::Empty);
    let (stop, shutdown) = watch::channel(false);
    let handles = spawn_on(&double, shutdown);

    // First tick of every daemon is immediate.
    settle().await;
    assert_eq!(double.calls(), calls(1, 1, 1));

    advance(Duration::from_secs(14)).await;
    settle().await;
    assert_eq!(double.calls(), calls(1, 1, 1));

    advance(Duration::from_secs(1)).await; // t = 15 s
    settle().await;
    assert_eq!(double.calls(), calls(2, 1, 1));

    step(Duration::from_secs(15)).await; // t = 30 s
    assert_eq!(double.calls(), calls(3, 2, 1));

    step(Duration::from_secs(3585 - 30)).await; // t = 59m45s
    assert_eq!(double.calls(), calls(240, 120, 1));

    step(Duration::from_secs(15)).await; // t = 1 h
    assert_eq!(double.calls(), calls(241, 121, 2));

    stop.send(true).unwrap();
    handles.join().await.expect("clean stop");
}

#[tokio::test(start_paused = true)]
async fn shutdown_stops_every_daemon_promptly() {
    let double = TestStorage::detached(Mode::Empty);
    let (stop, shutdown) = watch::channel(false);
    let handles = spawn_on(&double, shutdown);
    settle().await;
    step(Duration::from_secs(20)).await;
    assert_eq!(double.calls(), calls(2, 1, 1));

    // `false` is not a stop signal.
    stop.send(false).unwrap();
    step(Duration::from_secs(10)).await; // t = 30 s
    assert_eq!(double.calls(), calls(3, 2, 1));
    assert!(!handles.is_finished());

    let requested = Instant::now();
    stop.send(true).unwrap();
    handles.join().await.expect("clean stop");
    assert_eq!(
        Instant::now(),
        requested,
        "shutdown must not wait for the next tick"
    );

    step(Duration::from_secs(2 * 3600)).await;
    assert_eq!(double.calls(), calls(3, 2, 1), "no tick after shutdown");
}

#[tokio::test(start_paused = true)]
async fn already_requested_shutdown_runs_nothing() {
    let double = TestStorage::detached(Mode::Empty);
    let (_stop, shutdown) = watch::channel(true);
    let handles = spawn_on(&double, shutdown);
    handles.join().await.expect("clean stop");
    assert_eq!(double.calls(), Calls::default());
}

#[tokio::test(start_paused = true)]
async fn dropped_shutdown_sender_stops_daemons() {
    let double = TestStorage::detached(Mode::Empty);
    let (stop, shutdown) = watch::channel(false);
    let handles = spawn_on(&double, shutdown);
    settle().await;
    drop(stop);
    let requested = Instant::now();
    handles.join().await.expect("clean stop");
    assert_eq!(Instant::now(), requested);
    assert_eq!(double.calls(), calls(1, 1, 1));
}

#[tokio::test(start_paused = true)]
async fn storage_errors_never_stop_the_loops() {
    let double = TestStorage::detached(Mode::Fail);
    let (stop, shutdown) = watch::channel(false);
    let handles = spawn_on(&double, shutdown);
    settle().await;
    // Letters and replies fail independently: both are attempted every tick.
    assert_eq!(double.calls(), calls(1, 1, 1));

    step(Duration::from_secs(3600)).await;
    assert_eq!(double.calls(), calls(241, 121, 2));
    assert!(!handles.is_finished());

    double.set_mode(Mode::Empty);
    step(Duration::from_secs(30)).await;
    assert_eq!(double.calls(), calls(243, 122, 2));

    stop.send(true).unwrap();
    handles.join().await.expect("no daemon died");
}

#[tokio::test(start_paused = true)]
async fn panicking_ticks_never_stop_the_loops() {
    let double = TestStorage::detached(Mode::Panic);
    let (stop, shutdown) = watch::channel(false);
    let handles = spawn_on(&double, shutdown);
    settle().await;
    step(Duration::from_secs(30)).await;
    // Each dispatch stage contains its own panic: replies are attempted on
    // every tick even though the letters stage panics every time.
    assert_eq!(double.calls(), calls(3, 2, 1));
    assert!(!handles.is_finished());

    double.set_mode(Mode::Empty);
    step(Duration::from_secs(15)).await;
    assert_eq!(double.calls(), calls(4, 2, 1));

    stop.send(true).unwrap();
    handles
        .join()
        .await
        .expect("panics are contained inside the loop");
}

#[tokio::test(start_paused = true)]
async fn letter_stage_panics_never_starve_replies() {
    let double = TestStorage::detached(Mode::Empty);
    double.panic_letter_takes(true);
    let (stop, shutdown) = watch::channel(false);
    let handles = spawn_on(&double, shutdown);
    settle().await;
    step(Duration::from_secs(45)).await;
    assert_eq!(double.calls(), calls(4, 2, 1));
    stop.send(true).unwrap();
    handles
        .join()
        .await
        .expect("panics are contained inside the loop");
}

/// Shutdown during a long drain: the batch in flight is committed and its
/// events published, then the dispatch daemon stops (no further batches, no
/// reply stage) instead of draining up to 100 batches per stage.
#[tokio::test(start_paused = true)]
async fn shutdown_mid_drain_stops_after_the_batch_in_flight() {
    let double = TestStorage::detached(Mode::Full);
    double.set_latency(Op::TakeLetters, Duration::from_secs(1));
    let bus = EventBus::default();
    let mut rx = bus.subscribe();
    let scheduler = Scheduler::new(double.clone(), settings(), bus.clone())
        .with_clock(Arc::new(ManualClock::new(t0())) as Arc<dyn Clock>)
        .with_dispatch_batch(3);
    let (stop, shutdown) = watch::channel(false);
    let handles = scheduler.spawn(shutdown);

    settle().await;
    for _ in 0..2 {
        advance(Duration::from_secs(1)).await;
        settle().await;
    }
    advance(Duration::from_millis(500)).await;
    settle().await;
    // Batches 1 and 2 published, batch 3 in flight (half way).
    assert_eq!(
        (double.calls().take_letters, double.calls().take_replies),
        (3, 0)
    );
    assert_eq!(drain(&mut rx).len(), 6);

    let requested = Instant::now();
    stop.send(true).unwrap();
    handles.join().await.expect("clean stop");
    assert_eq!(
        Instant::now() - requested,
        Duration::from_millis(500),
        "only the batch in flight is awaited"
    );
    assert_eq!(
        (double.calls().take_letters, double.calls().take_replies),
        (3, 0)
    );
    let events = drain(&mut rx);
    assert_eq!(
        events.len(),
        3,
        "the batch in flight still has its events published"
    );
    assert!(
        events
            .iter()
            .all(|event| matches!(event, HzEvent::LetterAvailable(_)))
    );
}

/// The same for the reply stage.
#[tokio::test(start_paused = true)]
async fn shutdown_mid_reply_drain_stops_after_the_batch_in_flight() {
    let double = TestStorage::detached(Mode::Empty);
    let bus = EventBus::default();
    let mut rx = bus.subscribe();
    let scheduler = Scheduler::new(double.clone(), settings(), bus.clone())
        .with_clock(Arc::new(ManualClock::new(t0())) as Arc<dyn Clock>)
        .with_dispatch_batch(2);
    let (stop, shutdown) = watch::channel(false);
    let handles = scheduler.spawn(shutdown);
    settle().await;
    assert_eq!(double.calls(), calls(1, 1, 1));

    double.set_mode(Mode::Full);
    double.set_latency(Op::TakeReplies, Duration::from_secs(1));
    advance(DISPATCH).await; // second dispatch tick: letters drain 100 full batches, replies start
    settle().await;
    advance(Duration::from_secs(1)).await;
    settle().await;
    let replies_before = double.calls().take_replies;
    assert_eq!(
        replies_before, 3,
        "first reply batch published, second in flight"
    );

    stop.send(true).unwrap();
    handles.join().await.expect("clean stop");
    assert_eq!(double.calls().take_replies, replies_before);
    let delivered = drain(&mut rx)
        .into_iter()
        .filter(|event| matches!(event, HzEvent::ReplyDelivered(_)))
        .count();
    assert_eq!(delivered, 4, "both reply batches taken were published");
}

/// An hourly origin purge that is still deleting batches does not hold up
/// shutdown: it is abandoned (it is idempotent and publishes nothing).
#[tokio::test(start_paused = true)]
async fn shutdown_abandons_an_origin_purge_in_flight() {
    let double = TestStorage::detached(Mode::Empty);
    double.set_latency(Op::Purge, Duration::from_secs(600));
    let (stop, shutdown) = watch::channel(false);
    let handles = spawn_on(&double, shutdown);
    settle().await;
    step(Duration::from_secs(30)).await;
    assert_eq!(double.calls(), calls(3, 2, 1));

    let requested = Instant::now();
    stop.send(true).unwrap();
    handles.join().await.expect("clean stop");
    assert_eq!(
        Instant::now(),
        requested,
        "the purge in flight is not awaited"
    );
}

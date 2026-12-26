//! A timer command that blocked on a full command queue, and what the task
//! does next.
//!
//! The second call of the SAME command is the retry and sends what the first
//! one built; the API differential pins that against the C. These tests are
//! the other half: a call that is NOT that command must not be sent with its
//! value. It was, and a period arriving as a start's command time kept the
//! daemon reloading towards a tick in the future for ever, which is how the
//! `kernel_api` fuzz target timed out.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "hammer/mod.rs"]
mod hammer;

use hammer::{Counting, K, TestPort};
use rusty_rtos_core::handle::{TaskHandle, TimerHandle};
use rusty_rtos_kernel_core::Wait;

struct Bed {
    k: K,
    me: TaskHandle,
    daemon: TaskHandle,
    a: TimerHandle,
    b: TimerHandle,
}

fn switch_to(k: &mut K, task: TaskHandle) {
    for _ in 0..50 {
        if k.current() == task {
            return;
        }
        k.task_yield();
    }
    panic!("{task:?} never ran");
}

/// A task running, the daemon held off, and a command queue with no room.
fn full() -> Bed {
    let mut k = K::new(TestPort::default(), Counting::default()).unwrap();
    let me = k.create_task("app", 4).unwrap();
    let daemon = k.start_scheduler().unwrap().timer;
    let a = k.timer_create("a", 10, true, 0, 0).unwrap();
    let b = k.timer_create("b", 10, true, 0, 0).unwrap();
    k.suspend(Some(daemon)).unwrap();
    switch_to(&mut k, me);
    while let Ok(Wait::Ready(true)) = k.timer_stop(a, 0) {}
    Bed {
        k,
        me,
        daemon,
        a,
        b,
    }
}

/// The daemon takes one message, and `me` runs again.
fn make_room(bed: &mut Bed) {
    bed.k.resume(bed.daemon).unwrap();
    switch_to(&mut bed.k, bed.daemon);
    let took = bed.k.timer_receive_command(0);
    assert!(matches!(took, Ok(Wait::Ready(Some(_)))), "{took:?}");
    bed.k.suspend(Some(bed.daemon)).unwrap();
    switch_to(&mut bed.k, bed.me);
}

/// The last message in the queue, as its `Debug` form.
fn newest(k: &mut K) -> String {
    let mut last = String::new();
    while let Ok(Wait::Ready(Some(m))) = k.timer_receive_command(0) {
        last = format!("{m:?}");
    }
    last
}

#[test]
fn another_command_does_not_inherit_the_blocked_ones_value() {
    for aborted in [false, true] {
        let mut bed = full();
        let blocked = bed.k.timer_change_period(bed.a, 500, 50).unwrap();
        assert_eq!(blocked, Wait::Blocked);
        if aborted {
            bed.k.abort_delay(bed.me).unwrap();
        }
        make_room(&mut bed);
        let now = bed.k.tick_count();
        assert_eq!(bed.k.timer_start(bed.b, 0), Ok(Wait::Ready(true)));
        let sent = newest(&mut bed.k);
        assert!(
            sent.contains("command: Start,") && sent.contains(&format!("value: {now},")),
            "aborted {aborted}: at tick {now} the daemon is sent {sent}"
        );
    }
}

#[test]
fn the_same_command_for_another_timer_is_another_command() {
    let mut bed = full();
    assert_eq!(bed.k.timer_start(bed.a, 50), Ok(Wait::Blocked));
    let sample = bed.k.tick_count();
    make_room(&mut bed);
    bed.k.increment_tick();
    switch_to(&mut bed.k, bed.me);
    let now = bed.k.tick_count();
    assert_ne!(now, sample);
    assert_eq!(bed.k.timer_start(bed.b, 0), Ok(Wait::Ready(true)));
    let sent = newest(&mut bed.k);
    assert!(sent.contains(&format!("value: {now},")), "{sent}");
}

#[test]
fn a_new_period_is_the_one_the_caller_asked_for() {
    let mut bed = full();
    assert_eq!(bed.k.timer_change_period(bed.a, 500, 50), Ok(Wait::Blocked));
    make_room(&mut bed);
    let again = bed.k.timer_change_period(bed.a, 7, 0);
    assert_eq!(again, Ok(Wait::Ready(true)));
    let sent = newest(&mut bed.k);
    assert!(sent.contains("value: 7,"), "{sent}");
}

#[test]
fn a_blocked_pended_call_is_not_a_blocked_command() {
    let mut bed = full();
    // A command that blocked, was retried and got in, long ago...
    assert_eq!(bed.k.timer_start(bed.a, 50), Ok(Wait::Blocked));
    make_room(&mut bed);
    assert_eq!(bed.k.timer_start(bed.a, 50), Ok(Wait::Ready(true)));
    // ...then a pended call that blocks and is given up.
    let pended = bed.k.timer_pend_function_call(1, 2, 3, 50);
    assert_eq!(pended, Ok(Wait::Blocked));
    make_room(&mut bed);
    for _ in 0..3 {
        bed.k.increment_tick();
        switch_to(&mut bed.k, bed.me);
    }
    let now = bed.k.tick_count();
    assert_eq!(bed.k.timer_start(bed.a, 0), Ok(Wait::Ready(true)));
    let sent = newest(&mut bed.k);
    assert!(sent.contains(&format!("value: {now},")), "{sent}");
}

#[test]
fn the_retry_still_sends_the_first_calls_sample() {
    let mut bed = full();
    let sample = bed.k.tick_count();
    assert_eq!(bed.k.timer_start(bed.b, 50), Ok(Wait::Blocked));
    bed.k.increment_tick();
    make_room(&mut bed);
    assert_ne!(bed.k.tick_count(), sample);
    assert_eq!(bed.k.timer_start(bed.b, 50), Ok(Wait::Ready(true)));
    let sent = newest(&mut bed.k);
    assert!(sent.contains(&format!("value: {sample},")), "{sent}");
}

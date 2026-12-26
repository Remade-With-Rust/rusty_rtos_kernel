//! Objects and tasks deleted while something still points at them.
//!
//! The C calls these undefined and dereferences freed memory. Here a stale
//! handle is a typed error, and a typed error must leave the kernel as it
//! found it: no scheduler left suspended, no critical section left open.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "hammer/mod.rs"]
mod hammer;

use hammer::{Counting, K, TestPort};
use rusty_rtos_core::error::Error;
use rusty_rtos_core::handle::TaskHandle;
use rusty_rtos_core::isr::Woken;
use rusty_rtos_kernel_core::kernel::NotifyAction;
use rusty_rtos_kernel_core::{TaskState, Wait};

fn switch_to(k: &mut K, task: TaskHandle) {
    for _ in 0..50 {
        if k.current() == task {
            return;
        }
        k.task_yield();
    }
    panic!("{task:?} never ran");
}

/// `hi` (3) and `lo` (2), the daemon out of the way, `hi` running.
fn two() -> (K, TaskHandle, TaskHandle) {
    let mut k = K::new(TestPort::default(), Counting::default()).unwrap();
    let hi = k.create_task("hi", 3).unwrap();
    let lo = k.create_task("lo", 2).unwrap();
    let daemon = k.start_scheduler().unwrap().timer;
    k.suspend(Some(daemon)).unwrap();
    switch_to(&mut k, hi);
    (k, hi, lo)
}

fn balanced(k: &K) {
    assert_eq!(
        k.scheduler_suspended(),
        0,
        "the scheduler is still suspended"
    );
    assert_eq!(k.port().nesting(), 0, "a critical section is still open");
}

#[test]
fn a_send_whose_reader_was_deleted_still_sends() {
    let (mut k, hi, lo) = two();
    let s = k.stream_buffer_create(16, 1).unwrap();
    let blocked = k.stream_buffer_receive(s, &mut [0; 4], 50);
    assert_eq!(blocked, Ok(Wait::Blocked));
    switch_to(&mut k, lo);
    k.task_delete(Some(hi)).unwrap();

    assert_eq!(k.stream_buffer_send(s, &[1, 2, 3], 0), Ok(Wait::Ready(3)));
    balanced(&k);
    assert_eq!(k.stream_buffer_send_from_isr(s, &[4]), Ok((1, Woken::NO)));
    let mut out = [0; 8];
    assert_eq!(k.stream_buffer_receive(s, &mut out, 0), Ok(Wait::Ready(4)));
    assert_eq!(out, [1, 2, 3, 4, 0, 0, 0, 0]);
    balanced(&k);
}

#[test]
fn an_interrupts_send_whose_reader_was_deleted_still_sends() {
    let (mut k, hi, lo) = two();
    let s = k.stream_buffer_create(16, 1).unwrap();
    let blocked = k.stream_buffer_receive(s, &mut [0; 4], 50);
    assert_eq!(blocked, Ok(Wait::Blocked));
    switch_to(&mut k, lo);
    k.task_delete(Some(hi)).unwrap();

    assert_eq!(k.stream_buffer_send_from_isr(s, &[4]), Ok((1, Woken::NO)));
    // Nobody is waiting any more, so the ring can be reset again.
    assert_eq!(k.stream_buffer_reset(s), Ok(true));
}

#[test]
fn a_receive_whose_writer_was_deleted_still_receives() {
    for from_isr in [false, true] {
        let (mut k, hi, lo) = two();
        let s = k.stream_buffer_create(4, 1).unwrap();
        assert_eq!(k.stream_buffer_send(s, &[9; 4], 0), Ok(Wait::Ready(4)));
        let blocked = k.stream_buffer_send(s, &[8; 2], 50);
        assert_eq!(blocked, Ok(Wait::Blocked));
        switch_to(&mut k, lo);
        k.task_delete(Some(hi)).unwrap();

        let mut out = [0; 4];
        if from_isr {
            let got = k.stream_buffer_receive_from_isr(s, &mut out);
            assert_eq!(got, Ok((4, Woken::NO)));
        } else {
            let got = k.stream_buffer_receive(s, &mut out, 0);
            assert_eq!(got, Ok(Wait::Ready(4)));
        }
        assert_eq!(out, [9; 4]);
        balanced(&k);
        assert_eq!(k.stream_buffer_reset(s), Ok(true));
    }
}

#[test]
fn a_create_the_arena_refuses_gives_its_bytes_back() {
    let (mut k, _, _) = two();
    let mut made = Vec::new();
    while let Ok(s) = k.stream_buffer_create(8, 1) {
        made.push(s);
    }
    // Out of descriptors, not out of bytes: four of nine bytes are gone.
    assert_eq!(made.len(), 4);
    for _ in 0..100 {
        assert_eq!(k.stream_buffer_create(8, 1), Err(Error::Full));
    }
    k.stream_buffer_delete(made.pop().unwrap()).unwrap();
    // 256 bytes, 27 in use: the rest is still there to be had.
    assert!(k.stream_buffer_create(200, 1).is_ok());
}

#[test]
fn a_member_of_a_deleted_set_goes_on_working() {
    let (mut k, hi, lo) = two();
    let set = k.queue_create_set(4).unwrap();
    let q = k.queue_create(4).unwrap();
    assert_eq!(k.queue_add_to_set(q, set), Ok(true));
    k.queue_delete(set).unwrap();

    assert_eq!(k.queue_send(q, 7, 0), Ok(Wait::Ready(())));
    balanced(&k);
    assert_eq!(k.queue_send_from_isr(q, 8), Ok(Woken::NO));
    assert_eq!(k.queue_receive(q, 0), Ok(Wait::Ready(7)));
    assert_eq!(k.queue_receive(q, 0), Ok(Wait::Ready(8)));

    // It is a plain queue again: a send wakes the task waiting on it, and
    // another set may have it.
    assert_eq!(k.queue_receive(q, 50), Ok(Wait::Blocked));
    switch_to(&mut k, lo);
    assert_eq!(k.queue_send(q, 9, 0), Ok(Wait::Ready(())));
    switch_to(&mut k, hi);
    assert_eq!(k.queue_receive(q, 50), Ok(Wait::Ready(9)));
    let other = k.queue_create_set(4).unwrap();
    assert_eq!(k.queue_add_to_set(q, other), Ok(true));
    balanced(&k);
}

#[test]
fn a_member_of_a_deleted_set_may_join_another() {
    let (mut k, _, _) = two();
    let set = k.queue_create_set(4).unwrap();
    let q = k.queue_create(4).unwrap();
    assert_eq!(k.queue_add_to_set(q, set), Ok(true));
    let other = k.queue_create_set(4).unwrap();
    assert_eq!(k.queue_add_to_set(q, other), Ok(false));
    k.queue_delete(set).unwrap();
    assert_eq!(k.queue_add_to_set(q, other), Ok(true));
}

#[test]
fn a_task_that_deleted_itself_cannot_be_suspended() {
    let (mut k, hi, lo) = two();
    k.task_delete(None).unwrap();
    switch_to(&mut k, lo);
    // The idle task has not run, so `hi` still has its slot.
    assert_eq!(k.suspend(Some(hi)), Err(Error::Gone));
    balanced(&k);
    k.resume(hi).unwrap();
    assert_eq!(k.current(), lo, "nor brought back");
    k.check_tasks_waiting_termination();

    let next = k.create_task("next", 1).unwrap();
    balanced(&k);
    assert_eq!(next.index(), hi.index(), "the slot is the same one");
    k.suspend(Some(lo)).unwrap();
    switch_to(&mut k, next);
}

#[test]
fn a_notification_leaves_no_event_item_behind() {
    let (mut k, hi, lo) = two();
    let q = k.queue_create(1).unwrap();
    // A wait aborted and never finished: the slot still says "waiting".
    assert_eq!(k.notify_take(0, true, 50), Ok(Wait::Blocked));
    switch_to(&mut k, lo);
    k.abort_delay(hi).unwrap();
    switch_to(&mut k, hi);
    // The task blocks on a queue instead, and a notification wakes it.
    assert_eq!(k.queue_receive(q, 50), Ok(Wait::Blocked));
    switch_to(&mut k, lo);
    k.notify(hi, 0, 0, NotifyAction::Increment).unwrap();
    switch_to(&mut k, hi);
    // It was still on the queue's list, and could not block again.
    let other = k.queue_create(1).unwrap();
    assert_eq!(k.queue_receive(other, 50), Ok(Wait::Blocked));
    balanced(&k);
}

#[test]
fn a_notification_does_not_revive_a_task_that_deleted_itself() {
    let (mut k, hi, lo) = two();
    assert_eq!(k.notify_take(0, true, 50), Ok(Wait::Blocked));
    switch_to(&mut k, lo);
    k.abort_delay(hi).unwrap();
    switch_to(&mut k, hi);
    k.task_delete(None).unwrap();
    switch_to(&mut k, lo);
    k.notify(hi, 0, 0, NotifyAction::Increment).unwrap();
    assert_eq!(k.current(), lo);
    k.check_tasks_waiting_termination();
    let next = k.create_task("next", 1).unwrap();
    balanced(&k);
    assert_eq!(next.index(), hi.index());
}

#[test]
fn a_give_by_another_task_does_not_wake_a_blocked_holder() {
    let (mut k, hi, lo) = two();
    let m = k.mutex_create().unwrap();
    let q = k.queue_create(1).unwrap();
    k.suspend(Some(hi)).unwrap();
    switch_to(&mut k, lo);
    // `lo` holds the mutex and `hi` wants it, so `lo` inherits; then `lo`
    // blocks on a queue, holding it.
    assert_eq!(k.semaphore_take(m, 0), Ok(Wait::Ready(())));
    k.resume(hi).unwrap();
    switch_to(&mut k, hi);
    assert_eq!(k.semaphore_take(m, 50), Ok(Wait::Blocked));
    switch_to(&mut k, lo);
    assert_eq!(k.priority_of(None), Ok(3));
    assert_eq!(k.queue_receive(q, 90), Ok(Wait::Blocked));

    let third = k.create_task("third", 1).unwrap();
    switch_to(&mut k, third);
    let _ = k.semaphore_give(m).unwrap();
    assert_eq!(k.priority_of(Some(lo)), Ok(2), "the inheritance is over");
    assert_eq!(k.state_of(lo), Ok(TaskState::Blocked), "and it still waits");
    let _ = k.queue_send(q, 1, 0).unwrap();
    k.suspend(Some(hi)).unwrap();
    switch_to(&mut k, lo);
    assert_eq!(k.queue_receive(q, 90), Ok(Wait::Ready(1)));
    balanced(&k);
}

#[test]
fn a_task_deleted_before_its_create_finished_leaves_no_section_open() {
    let (mut k, hi, lo) = two();
    let before = k.task_count();
    assert_eq!(k.notify_take(0, true, 50), Ok(Wait::Blocked));
    switch_to(&mut k, lo);
    // The interrupt's yield is taken inside `lo`'s create, so `hi` runs while
    // the new task is on no list yet, and deletes it.
    let _ = k
        .notify_from_isr(hi, 0, 0, NotifyAction::Increment)
        .unwrap();
    let half_made = k.create_task("new", 1).unwrap();
    assert_eq!(k.current(), hi, "the create was interrupted");
    k.task_delete(Some(half_made)).unwrap();

    // `lo` resumes in the middle of the create, for a task that is gone.
    k.suspend(Some(hi)).unwrap();
    switch_to(&mut k, lo);
    while k.resume_pending() {}
    balanced(&k);
    assert_eq!(k.task_count(), before);
}

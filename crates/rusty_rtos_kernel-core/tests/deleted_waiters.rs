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
use rusty_rtos_kernel_core::Wait;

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

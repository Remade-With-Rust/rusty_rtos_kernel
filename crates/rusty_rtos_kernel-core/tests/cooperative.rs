//! `configUSE_PREEMPTION 0` on one core: a woken task waits for the running
//! one to give the CPU up.
//!
//! The C's `queueYIELD_IF_USING_PREEMPTION()` and
//! `taskYIELD_ANY_CORE_IF_USING_PREEMPTION()` are empty in that build, so no
//! call that only WAKES somebody may switch. A call that blocks still does.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "hammer/mod.rs"]
mod hammer;

use hammer::{Counting, TestPort};
use rusty_rtos_core::config::Config;
use rusty_rtos_core::handle::{EventGroupHandle, QueueHandle, StreamBufferHandle, TaskHandle};
use rusty_rtos_core::hooks::NoTickHook;
use rusty_rtos_core::tick::Bits32;
use rusty_rtos_kernel_core::kernel::NotifyAction;
use rusty_rtos_kernel_core::{Kernel, Wait, list_slots_for, lists_for};

struct Cooperative;

impl Config for Cooperative {
    type Tick = Bits32;
    const TICK_RATE_HZ: u32 = 100;
    const MAX_PRIORITIES: u8 = 5;
    const MINIMAL_STACK_SIZE: usize = 1;
    const MAX_TASK_NAME_LEN: usize = 8;
    const TIMER_TASK_PRIORITY: u8 = 4;
    const TIMER_TASK_STACK_DEPTH: usize = 1;
    const TIMER_QUEUE_LENGTH: usize = 2;
    const NOTIFICATION_ARRAY_ENTRIES: usize = 1;
    const USE_TIME_SLICING: bool = false;
    const USE_PREEMPTION: bool = false;
}

const LISTS: usize = lists_for(5, 5, 1);

type K = Kernel<
    Cooperative,
    TestPort,
    Counting,
    NoTickHook,
    4,
    { list_slots_for(4, 0, LISTS) },
    LISTS,
    5,
    8,
    1,
    16,
    0,
    1,
    2,
>;

struct Objects {
    hi: TaskHandle,
    queue: QueueHandle,
    full: QueueHandle,
    mutex: QueueHandle,
    group: EventGroupHandle,
    stream: StreamBufferHandle,
}

/// `lo` (2) running, `hi` (3) parked by `block`, then `wake` from `lo`.
fn check(what: &str, block: fn(&mut K, &Objects), wake: fn(&mut K, &Objects)) {
    let mut k = K::new(TestPort::default(), Counting::default()).unwrap();
    let hi = k.create_task("hi", 3).unwrap();
    let lo = k.create_task("lo", 2).unwrap();
    let daemon = k.start_scheduler().unwrap().timer;
    k.suspend(Some(daemon)).unwrap();
    let o = Objects {
        hi,
        queue: k.queue_create(1).unwrap(),
        full: k.queue_create(1).unwrap(),
        mutex: k.mutex_create().unwrap(),
        group: k.event_group_create().unwrap(),
        stream: k.stream_buffer_create(8, 1).unwrap(),
    };
    assert_eq!(k.queue_send(o.full, 1, 0), Ok(Wait::Ready(())));
    // `lo` takes the mutex first, with `hi` out of the way.
    k.suspend(Some(hi)).unwrap();
    assert_eq!(k.current(), lo);
    assert_eq!(k.semaphore_take(o.mutex, 0), Ok(Wait::Ready(())));
    k.resume(hi).unwrap();
    assert_eq!(k.current(), lo, "{what}: a resume switched");
    k.task_yield();
    assert_eq!(k.current(), hi);

    block(&mut k, &o);
    assert_eq!(
        k.current(),
        lo,
        "{what}: a call that blocks gives the CPU up"
    );
    wake(&mut k, &o);
    assert_eq!(k.current(), lo, "{what}: a call that only wakes switched");
    assert_eq!(k.port().nesting(), 0);
    k.task_yield();
    assert_eq!(k.current(), hi, "{what}: the woken task runs at the yield");
}

#[test]
fn a_call_that_only_wakes_does_not_switch() {
    check(
        "queue send",
        |k, o| assert_eq!(k.queue_receive(o.queue, 50), Ok(Wait::Blocked)),
        |k, o| assert_eq!(k.queue_send(o.queue, 7, 0), Ok(Wait::Ready(()))),
    );
    check(
        "queue receive",
        |k, o| assert_eq!(k.queue_send(o.full, 2, 50), Ok(Wait::Blocked)),
        |k, o| assert_eq!(k.queue_receive(o.full, 0), Ok(Wait::Ready(1))),
    );
    check(
        "queue reset",
        |k, o| assert_eq!(k.queue_send(o.full, 2, 50), Ok(Wait::Blocked)),
        |k, o| k.queue_reset(o.full).unwrap(),
    );
    check(
        "mutex give, with a priority to hand back",
        |k, o| assert_eq!(k.semaphore_take(o.mutex, 50), Ok(Wait::Blocked)),
        |k, o| assert_eq!(k.semaphore_give(o.mutex), Ok(Wait::Ready(()))),
    );
    check(
        "notify",
        |k, _| assert_eq!(k.notify_take(0, true, 50), Ok(Wait::Blocked)),
        |k, o| {
            k.notify(o.hi, 0, 1, NotifyAction::Increment).unwrap();
        },
    );
    check(
        "event group set",
        |k, o| {
            let waiting = k.event_group_wait_bits(o.group, 1, true, false, 50);
            assert_eq!(waiting, Ok(Wait::Blocked));
        },
        |k, o| {
            k.event_group_set_bits(o.group, 1).unwrap();
        },
    );
    check(
        "stream buffer send",
        |k, o| {
            let waiting = k.stream_buffer_receive(o.stream, &mut [0; 4], 50);
            assert_eq!(waiting, Ok(Wait::Blocked));
        },
        |k, o| assert_eq!(k.stream_buffer_send(o.stream, &[1], 0), Ok(Wait::Ready(1))),
    );
    check(
        "abort delay",
        |k, _| {
            let _ = k.delay(50);
        },
        |k, o| assert_eq!(k.abort_delay(o.hi), Ok(true)),
    );
}

#[test]
fn a_peek_that_wakes_another_reader_does_not_switch() {
    check(
        "queue peek",
        |k, o| assert_eq!(k.queue_peek(o.queue, 50), Ok(Wait::Blocked)),
        |k, o| {
            assert_eq!(k.queue_send_from_isr(o.queue, 7).map(|_| ()), Ok(()));
            assert_eq!(k.queue_peek(o.queue, 0), Ok(Wait::Ready(7)));
        },
    );
}

#[test]
fn a_wake_while_suspended_does_not_switch_at_the_resume() {
    check(
        "resume all",
        |k, o| assert_eq!(k.queue_receive(o.queue, 50), Ok(Wait::Blocked)),
        |k, o| {
            k.suspend_all();
            let _ = k.queue_send_from_isr(o.queue, 7).unwrap();
            assert!(!k.resume_all(), "it answers that it did not yield");
        },
    );
}

//! The order in which tasks woken under a suspended scheduler become ready.
//!
//! `vTaskGenericNotifyGiveFromISR`, `xTaskGenericNotifyFromISR` and
//! `xTaskRemoveFromEventList` all put the task on `xPendingReadyList` with
//! `listINSERT_END`, so `xTaskResumeAll` readies them in the order the
//! interrupts woke them, whatever woke them.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "hammer/mod.rs"]
mod hammer;

use hammer::{Counting, K, TestPort};
use rusty_rtos_core::handle::TaskHandle;
use rusty_rtos_kernel_core::Wait;
use rusty_rtos_kernel_core::kernel::NotifyAction;

fn switch_to(k: &mut K, task: TaskHandle) {
    for _ in 0..50 {
        if k.current() == task {
            return;
        }
        k.task_yield();
    }
    panic!("{task:?} never ran");
}

#[test]
fn tasks_woken_under_suspension_are_readied_in_the_order_they_woke() {
    let mut k = K::new(TestPort::default(), Counting::default()).unwrap();
    let first = k.create_task("first", 3).unwrap();
    let second = k.create_task("second", 3).unwrap();
    let low = k.create_task("low", 2).unwrap();
    let runner = k.create_task("runner", 1).unwrap();
    let daemon = k.start_scheduler().unwrap().timer;
    k.suspend(Some(daemon)).unwrap();
    let q = k.queue_create(1).unwrap();
    let r = k.queue_create(1).unwrap();

    switch_to(&mut k, first);
    assert_eq!(k.queue_receive(q, 50), Ok(Wait::Blocked));
    switch_to(&mut k, second);
    assert_eq!(k.notify_take(0, true, 50), Ok(Wait::Blocked));
    switch_to(&mut k, low);
    assert_eq!(k.queue_receive(r, 50), Ok(Wait::Blocked));
    switch_to(&mut k, runner);

    k.suspend_all();
    let _ = k.queue_send_from_isr(r, 1).unwrap();
    let _ = k.queue_send_from_isr(q, 1).unwrap();
    // Sorted by priority this one would go in front of `low`, and with it in
    // front of `first`, which has the same priority and woke before it.
    let _ = k
        .notify_from_isr(second, 0, 1, NotifyAction::Increment)
        .unwrap();
    assert!(k.resume_all());
    assert_eq!(k.current(), first, "the first to wake is the first to run");
    k.task_yield();
    assert_eq!(k.current(), second);
}

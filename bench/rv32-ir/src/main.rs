//! The kernel's exact rv32 rows: retired instructions per scenario.
//!
//! Every row is a scenario that returns to the state it started from, looped,
//! on its own kernel and in its own function, so one row's register pressure
//! is not another's. The task switch is `switch_context`, called where the
//! port's software interrupt would have called it.
//!
//! Each area has a row for the common case and one shaped differently: hit and
//! miss, woken and polled, one waiter and several, short and long payloads,
//! lists in order and out of order. A row's anchor folds every answer the
//! kernel gave, and at the end the tick, the running task and every task's
//! state and priority.
#![no_std]
#![no_main]
use panic_halt as _;
use riscv as _;
mod rig;
use core::cell::Cell;
use core::hint::black_box as bb;
use rig::{pass, row};

use rusty_rtos_core::config::Config;
use rusty_rtos_core::error::{Error, Result};
use rusty_rtos_core::handle::{QueueHandle, TaskHandle, TimerHandle};
use rusty_rtos_core::hooks::TickHook;
use rusty_rtos_core::isr::Woken;
use rusty_rtos_core::port::Port;
use rusty_rtos_core::tick::Bits32;
use rusty_rtos_core::trace::NoTrace;
use rusty_rtos_kernel_core::kernel::NotifyAction as Act;
use rusty_rtos_kernel_core::{list_slots_for, lists_for, Kernel, Wait};
use rusty_rtos_port_riscv::RiscvPort;

const LAPS: u32 = if cfg!(feature = "tiny") { 6 } else { 200 };

// ------------------------------------------------------------- the kernels --

const PRIOS: u8 = 6;
const TASKS: usize = 10;
const QUEUES: usize = 8;
const SLOTS: usize = 64;
const BUFFERS: usize = 4;
const BYTES: usize = 512;
const TIMERS: usize = 10;
const GROUPS: usize = 2;
const CMDS: usize = 10;

macro_rules! config {
    ($name:ident, $cores:expr, $slicing:expr) => {
        struct $name;
        impl Config for $name {
            type Tick = Bits32;
            const TICK_RATE_HZ: u32 = 1000;
            const MAX_PRIORITIES: u8 = PRIOS;
            const MINIMAL_STACK_SIZE: usize = 128;
            const MAX_TASK_NAME_LEN: usize = 16;
            const TIMER_TASK_PRIORITY: u8 = 5;
            const TIMER_TASK_STACK_DEPTH: usize = 128;
            const TIMER_QUEUE_LENGTH: usize = CMDS;
            const NOTIFICATION_ARRAY_ENTRIES: usize = 2;
            const NUMBER_OF_CORES: u8 = $cores;
            const USE_TIME_SLICING: bool = $slicing;
        }
    };
}
config!(One, 1, true);
config!(Two, 2, true);

/// Timer callbacks and pended calls: what they saw goes into the anchor.
#[derive(Clone, Copy, Default)]
struct App {
    seen: u32,
}

impl<C: Config, P: Port> TickHook<Kern<C, P>> for App {
    fn tick(self, _k: &mut Kern<C, P>) -> Self {
        self
    }
    fn wants_tick(&self) -> bool {
        false
    }
    fn timer(k: &mut Kern<C, P>, t: TimerHandle, callback: u16, id: u64) {
        let s = k.tick_hook().seen;
        k.tick_hook_mut().seen = mix(mix(mix(s, t.to_raw()), u32::from(callback)), id as u32);
    }
    fn pended(k: &mut Kern<C, P>, function: u16, a: u64, b: u64) {
        let _ = k.event_group_pended_call(function, a, b);
        let s = k.tick_hook().seen;
        k.tick_hook_mut().seen = mix(mix(s, a as u32), b as u32);
    }
}

type Kern<C, P> = Kernel<
    C,
    P,
    NoTrace,
    App,
    TASKS,
    { list_slots_for(TASKS, TIMERS, lists_for(PRIOS, QUEUES, GROUPS)) },
    { lists_for(PRIOS, QUEUES, GROUPS) },
    QUEUES,
    SLOTS,
    BUFFERS,
    BYTES,
    TIMERS,
    GROUPS,
    CMDS,
>;
type K = Kern<One, RiscvPort>;
type S = Kern<Two, Duo>;

/// Two cores that a row steps by hand.
#[derive(Default)]
struct Duo {
    core: Cell<u8>,
    nesting: Cell<u32>,
}

impl Port for Duo {
    const COMMITS_SWITCH: bool = true;
    #[inline]
    fn yield_now(&self) {}
    #[inline]
    fn yield_from_isr(&self, _woken: Woken) {}
    #[inline]
    fn enter_critical(&self) {
        self.nesting.set(self.nesting.get().wrapping_add(1));
    }
    #[inline]
    fn exit_critical(&self) {
        self.nesting.set(self.nesting.get().wrapping_sub(1));
    }
    #[inline]
    fn set_interrupt_mask_from_isr(&self) -> u32 {
        0
    }
    #[inline]
    fn clear_interrupt_mask_from_isr(&self, _saved: u32) {}
    #[inline]
    fn in_isr(&self) -> bool {
        false
    }
    #[inline]
    fn core_id(&self) -> u8 {
        self.core.get()
    }
}

// ------------------------------------------------------------- the anchors --

#[inline(always)]
fn mix(h: u32, v: u32) -> u32 {
    (h.rotate_left(5) ^ v).wrapping_mul(0x0100_0193)
}

fn code(e: Error) -> u32 {
    match e {
        Error::Full => 0x1001,
        Error::Empty => 0x1002,
        Error::Gone => 0x1003,
        Error::InvalidArgument => 0x1004,
        Error::InvalidHandle => 0x1005,
        Error::NotActive => 0x1006,
        _ => 0x10ff,
    }
}

/// What an answer is worth to an anchor.
trait Tally {
    fn tally(self) -> u32;
}
impl Tally for () {
    #[inline(always)]
    fn tally(self) -> u32 {
        1
    }
}
impl Tally for bool {
    #[inline(always)]
    fn tally(self) -> u32 {
        2 + self as u32
    }
}
impl Tally for u8 {
    #[inline(always)]
    fn tally(self) -> u32 {
        self.into()
    }
}
impl Tally for u32 {
    #[inline(always)]
    fn tally(self) -> u32 {
        self
    }
}
impl Tally for u64 {
    #[inline(always)]
    fn tally(self) -> u32 {
        self as u32
    }
}
impl Tally for usize {
    #[inline(always)]
    fn tally(self) -> u32 {
        self as u32
    }
}
impl Tally for Woken {
    #[inline(always)]
    fn tally(self) -> u32 {
        (self == Woken::YES) as u32
    }
}
impl Tally for QueueHandle {
    #[inline(always)]
    fn tally(self) -> u32 {
        self.to_raw()
    }
}
impl<A: Tally, B: Tally> Tally for (A, B) {
    #[inline(always)]
    fn tally(self) -> u32 {
        mix(self.0.tally(), self.1.tally())
    }
}
impl<T: Tally> Tally for Option<T> {
    #[inline(always)]
    fn tally(self) -> u32 {
        match self {
            Some(v) => v.tally() ^ 0x5000_0000,
            None => 0x5fff_ffff,
        }
    }
}
impl<T: Tally> Tally for Wait<T> {
    #[inline(always)]
    fn tally(self) -> u32 {
        match self {
            Wait::Ready(v) => v.tally(),
            Wait::Blocked => 0xb10c_ced0,
        }
    }
}
impl<T: Tally> Tally for Result<T> {
    #[inline(always)]
    fn tally(self) -> u32 {
        match self {
            Ok(v) => v.tally(),
            Err(e) => code(e),
        }
    }
}

macro_rules! t {
    ($h:ident, $e:expr) => {
        $h = mix($h, Tally::tally($e))
    };
}

#[inline(never)]
fn state<C: Config, P: Port>(k: &Kern<C, P>, h: u32) -> u64 {
    let mut h = mix(h, k.tick_count() as u32);
    h = mix(h, k.current().to_raw());
    h = mix(h, k.tick_hook().seen);
    h = mix(h, k.stalls());
    h = mix(h, k.scheduler_suspended());
    for i in 0..TASKS {
        if let Some(task) = k.task_at(i) {
            h = mix(h, k.state_of(task).map_or(99, |s| s as u32));
            h = mix(h, u32::from(k.priority_of(Some(task)).unwrap_or(99)));
        }
    }
    u64::from(h) << 32 | u64::from(k.task_count() as u32)
}

// --------------------------------------------------------------- the set-up --

fn need<T>(r: Result<T>) -> T {
    match r {
        Ok(v) => v,
        Err(_) => panic!(),
    }
}

/// A started one-core kernel: `hi` (3) is running, `lo` (2) is ready, the
/// daemon is suspended unless a row drives it. The kernel is built outside
/// every bracket.
struct Bed {
    k: K,
    hi: TaskHandle,
    lo: TaskHandle,
    daemon: TaskHandle,
}

#[inline(never)]
fn bed() -> Bed {
    let mut k = need(K::new(RiscvPort::new(), NoTrace));
    let hi = need(k.create_task("hi", 3));
    let lo = need(k.create_task("lo", 2));
    let s = need(k.start_scheduler());
    need(k.suspend(Some(s.timer)));
    k.switch_context();
    if k.current() != hi {
        panic!()
    }
    Bed {
        k,
        hi,
        lo,
        daemon: s.timer,
    }
}

/// Four more tasks at the running priority or below, asleep for a long time:
/// a delayed list with something in it.
fn sleepers(b: &mut Bed) {
    for (i, name) in ["s0", "s1", "s2", "s3"].iter().enumerate() {
        let h = need(b.k.create_task(name, 4));
        b.k.switch_context();
        if b.k.current() != h {
            panic!()
        }
        need(b.k.delay(1_000_000 + 1000 * i as u64));
        b.k.switch_context();
    }
}

// ------------------------------------------------------------ notifications --

/// A give and a take that never block: a lightweight semaphore.
#[inline(never)]
fn notify_give_take(b: &mut Bed) -> u64 {
    let (k, me) = (&mut b.k, b.hi);
    let mut h = 0;
    for _ in 0..LAPS {
        t!(h, k.notify(bb(me), bb(0), 0, Act::Increment));
        t!(h, k.notify_take(bb(0), true, bb(10)));
    }
    state(k, h)
}

/// The higher task blocks in a take, the lower one gives, the higher takes.
#[inline(never)]
fn notify_wake(b: &mut Bed) -> u64 {
    let (k, hi) = (&mut b.k, b.hi);
    let mut h = 0;
    for _ in 0..LAPS {
        t!(h, k.notify_take(bb(0), true, bb(50)));
        k.switch_context();
        t!(h, k.notify(bb(hi), bb(0), 0, Act::Increment));
        k.switch_context();
        t!(h, k.notify_take(bb(0), true, bb(50)));
    }
    state(k, h)
}

/// Bits through `xTaskNotifyWait`, every action, woken from an interrupt and
/// from a task, on both slots, past sleeping tasks.
#[inline(never)]
fn notify_bits(b: &mut Bed) -> u64 {
    let (k, hi) = (&mut b.k, b.hi);
    let mut h = 0;
    for lap in 0..LAPS {
        let slot = bb(lap as usize & 1);
        t!(h, k.notify_wait(slot, 0, u32::MAX, bb(u64::from(lap) + 9)));
        k.switch_context();
        if lap & 1 == 0 {
            t!(h, k.notify_from_isr(bb(hi), slot, bb(lap), Act::SetBits));
        } else {
            t!(h, k.notify(bb(hi), slot, bb(lap), Act::Overwrite));
        }
        k.switch_context();
        t!(h, k.notify_wait(slot, 0, u32::MAX, bb(9)));
        t!(
            h,
            k.notify_and_query(bb(hi), slot, bb(lap ^ 0x55), Act::NoOverwrite)
        );
        t!(
            h,
            k.notify_and_query(bb(hi), slot, bb(lap), Act::NoOverwrite)
        );
        t!(h, k.notify_value(None, slot));
        t!(h, k.notify_value_clear(None, slot, bb(0xf)));
        t!(h, k.notify_state_clear(None, slot));
        t!(h, k.notify_state_clear(None, slot));
        t!(h, k.notify_wait(slot, 0, u32::MAX, bb(0)));
    }
    state(k, h)
}

/// A take that times out: the tick wakes it with nothing to take.
#[inline(never)]
fn notify_timeout(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let mut h = 0;
    for _ in 0..LAPS {
        t!(h, k.notify_take(bb(1), false, bb(2)));
        k.switch_context();
        for _ in 0..2 {
            if k.increment_tick() {
                k.switch_context();
            }
        }
        t!(h, k.notify_take(bb(1), false, bb(2)));
        t!(h, k.notify_take(bb(1), false, bb(0)));
    }
    state(k, h)
}

// ------------------------------------------------- stream, message buffers --

/// Eight bytes in, eight out, nobody waiting.
#[inline(never)]
fn stream_short(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let s = need(k.stream_buffer_create(64, 1));
    let data = bb([1u8, 2, 3, 4, 5, 6, 7, 8]);
    let mut out = [0u8; 8];
    let mut h = 0;
    for _ in 0..LAPS {
        t!(h, k.stream_buffer_send(bb(s), &data, bb(0)));
        t!(h, k.stream_buffer_receive(bb(s), &mut out, bb(0)));
        t!(h, out[7]);
    }
    state(k, h)
}

/// Long payloads that wrap, partial writes, polls that find it empty or full,
/// and a block time that is never needed.
#[inline(never)]
fn stream_mixed(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let s = need(k.stream_buffer_create(100, 10));
    let mut data = [0u8; 80];
    for (i, d) in data.iter_mut().enumerate() {
        *d = i as u8;
    }
    let data = bb(data);
    let mut out = [0u8; 80];
    let mut h = 0;
    for lap in 0..LAPS {
        let n = bb(37 + (lap as usize % 40));
        t!(h, k.stream_buffer_receive(bb(s), &mut out[..n], bb(0)));
        t!(h, k.stream_buffer_send(bb(s), &data[..n], bb(20)));
        t!(h, k.stream_buffer_send(bb(s), &data[..n], bb(0)));
        t!(h, k.stream_buffer_send(bb(s), &data[..n], bb(0)));
        t!(h, k.stream_buffer_bytes_available(bb(s)));
        t!(h, k.stream_buffer_receive(bb(s), &mut out[..n], bb(20)));
        t!(h, k.stream_buffer_receive(bb(s), &mut out, bb(0)));
        t!(h, k.stream_buffer_receive(bb(s), &mut out, bb(0)));
        t!(h, out[n - 1]);
    }
    state(k, h)
}

/// Whole messages, 0 to 23 bytes, two queued at a time.
#[inline(never)]
fn message_roundtrip(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let s = need(k.message_buffer_create(70));
    let data = bb([7u8; 24]);
    let mut out = [0u8; 24];
    let mut h = 0;
    for lap in 0..LAPS {
        let n = bb(lap as usize % 24);
        t!(h, k.stream_buffer_send(bb(s), &data[..n], bb(0)));
        t!(h, k.stream_buffer_send(bb(s), &data[..23 - n], bb(0)));
        t!(h, k.stream_buffer_next_message_length(bb(s)));
        t!(h, k.stream_buffer_receive(bb(s), &mut out, bb(0)));
        t!(h, k.stream_buffer_receive(bb(s), &mut out, bb(0)));
    }
    state(k, h)
}

/// A reader blocks, a writer wakes it.
#[inline(never)]
fn stream_reader_wake(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let s = need(k.stream_buffer_create(64, 1));
    let data = bb([1u8, 2, 3, 4]);
    let mut out = [0u8; 8];
    let mut h = 0;
    for _ in 0..LAPS {
        t!(h, k.stream_buffer_receive(bb(s), &mut out, bb(30)));
        k.switch_context();
        t!(h, k.stream_buffer_send(bb(s), &data, bb(0)));
        k.switch_context();
        t!(h, k.stream_buffer_receive(bb(s), &mut out, bb(30)));
    }
    state(k, h)
}

/// A writer blocks on a full message buffer, a reader makes room; and the
/// same buffer fed and drained from an interrupt.
#[inline(never)]
fn stream_writer_wake(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let s = need(k.message_buffer_create(32));
    let data = bb([1u8; 20]);
    let mut out = [0u8; 24];
    let mut h = 0;
    for lap in 0..LAPS {
        t!(h, k.stream_buffer_send_from_isr(bb(s), &data));
        t!(h, k.stream_buffer_send(bb(s), &data, bb(30)));
        k.switch_context();
        if lap & 1 == 0 {
            t!(h, k.stream_buffer_receive(bb(s), &mut out, bb(0)));
        } else {
            t!(h, k.stream_buffer_receive_from_isr(bb(s), &mut out));
        }
        k.switch_context();
        t!(h, k.stream_buffer_send(bb(s), &data, bb(30)));
        t!(h, k.stream_buffer_receive_from_isr(bb(s), &mut out));
    }
    state(k, h)
}

// ------------------------------------------------------------- event groups --

/// Set, read, clear, and a wait already satisfied: nobody blocks.
#[inline(never)]
fn group_flags(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let g = need(k.event_group_create());
    let mut h = 0;
    for _ in 0..LAPS {
        t!(h, k.event_group_set_bits(bb(g), bb(0b11)));
        t!(
            h,
            k.event_group_wait_bits(bb(g), bb(0b01), true, false, bb(10))
        );
        t!(h, k.event_group_bits(bb(g)));
        t!(
            h,
            k.event_group_wait_bits(bb(g), bb(0b01), false, true, bb(0))
        );
        t!(h, k.event_group_clear_bits(bb(g), bb(0b10)));
    }
    state(k, h)
}

/// One waiter, one set that satisfies it.
#[inline(never)]
fn group_wake(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let g = need(k.event_group_create());
    let mut h = 0;
    for _ in 0..LAPS {
        t!(h, k.event_group_wait_bits(bb(g), bb(1), true, true, bb(40)));
        k.switch_context();
        t!(h, k.event_group_set_bits(bb(g), bb(1)));
        k.switch_context();
        t!(h, k.event_group_wait_bits(bb(g), bb(1), true, true, bb(40)));
    }
    state(k, h)
}

/// Four waiters with different conditions: a set that satisfies none, one that
/// satisfies two, one that satisfies the rest.
#[inline(never)]
fn group_crowd(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let g = need(k.event_group_create());
    let mut w = [TaskHandle::NULL; 4];
    for (i, w) in w.iter_mut().enumerate() {
        *w = need(k.create_task("w", 4));
        let _ = i;
    }
    let mut h = 0;
    for _ in 0..LAPS {
        // Block all four; which one runs is the scheduler's business.
        for _ in 0..4 {
            k.switch_context();
            let me = k.current();
            let i = w.iter().position(|&x| x == me).unwrap_or(9) as u32;
            t!(
                h,
                k.event_group_wait_bits(bb(g), bb(3 << i), i & 1 == 0, i & 2 == 0, bb(500))
            );
        }
        k.switch_context();
        t!(h, k.event_group_set_bits(bb(g), bb(0x100)));
        t!(h, k.event_group_set_bits(bb(g), bb(0b00011)));
        t!(h, k.event_group_set_bits(bb(g), bb(0b11100)));
        for _ in 0..4 {
            k.switch_context();
            let me = k.current();
            let i = w.iter().position(|&x| x == me).unwrap_or(9) as u32;
            t!(
                h,
                k.event_group_wait_bits(bb(g), bb(3 << i), i & 1 == 0, i & 2 == 0, bb(500))
            );
            t!(h, k.delay(bb(1)));
        }
        k.switch_context();
        t!(h, k.event_group_clear_bits(bb(g), bb(0xfff)));
        t!(h, k.increment_tick());
    }
    state(k, h)
}

/// A rendezvous of two tasks, then a set handed over by an interrupt.
#[inline(never)]
fn group_sync(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let g = need(k.event_group_create());
    let mut h = 0;
    for _ in 0..LAPS {
        t!(h, k.event_group_sync(bb(g), bb(1), bb(3), bb(40)));
        k.switch_context();
        t!(h, k.event_group_sync(bb(g), bb(2), bb(3), bb(40)));
        k.switch_context();
        t!(h, k.event_group_sync(bb(g), bb(1), bb(3), bb(40)));
        t!(h, k.event_group_sync(bb(g), bb(1), bb(3), bb(0)));
        t!(h, k.event_group_set_bits_from_isr(bb(g), bb(8)));
        t!(h, k.process_one_timer_command(0));
        t!(h, k.event_group_clear_bits(bb(g), bb(0xff)));
    }
    state(k, h)
}

// ------------------------------------------------------ timers, the daemon --

/// One one-shot timer started, reset and stopped, the daemon draining.
#[inline(never)]
fn timer_commands(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let tm = need(k.timer_create("t", 100, false, 7, 1));
    let mut h = 0;
    for _ in 0..LAPS {
        t!(h, k.timer_start(bb(tm), bb(0)));
        t!(h, k.process_one_timer_command(0));
        t!(h, k.timer_reset(bb(tm), bb(0)));
        t!(h, k.process_one_timer_command(0));
        t!(h, k.timer_is_active(bb(tm)));
        t!(h, k.timer_stop(bb(tm), bb(0)));
        t!(h, k.process_one_timer_command(0));
        t!(h, k.process_one_timer_command(0));
    }
    state(k, h)
}

/// Serve every timer that is due, as `prvProcessTimerOrBlockTask` does.
#[inline(always)]
fn serve(k: &mut K) -> u32 {
    let mut n = 0;
    loop {
        let (now, switched) = k.timer_sample_time_now().unwrap_or((0, true));
        let (at, empty) = k.timer_next_expire();
        if switched || empty || at > now {
            return n;
        }
        let _ = k.process_expired_timer(at, now);
        n += 1;
    }
}

/// Eight timers, auto-reload and one-shot, periods out of order; the clock
/// runs and the daemon serves what is due.
#[inline(never)]
fn timer_wheel(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let mut tm = [TimerHandle::NULL; 8];
    for (i, t) in tm.iter_mut().enumerate() {
        *t = need(k.timer_create(
            "t",
            3 + ((i as u64 * 5) & 7),
            i & 3 != 3,
            i as u64,
            i as u16,
        ));
    }
    let mut h = 0;
    for lap in 0..LAPS {
        for &t in &tm {
            if lap == 0 || !k.timer_is_active(t).unwrap_or(true) {
                t!(h, k.timer_start(bb(t), bb(0)));
                t!(h, k.process_one_timer_command(0));
            }
        }
        t!(h, k.increment_tick());
        t!(h, serve(k));
    }
    state(k, h)
}

/// The daemon blocks on its queue, a task's command wakes it, a pended call
/// follows, and a full queue refuses.
#[inline(never)]
fn timer_daemon_wake(b: &mut Bed) -> u64 {
    let daemon = b.daemon;
    let k = &mut b.k;
    let tm = need(k.timer_create("t", 100, true, 7, 1));
    need(k.resume(daemon));
    k.switch_context();
    let mut h = 0;
    for _ in 0..LAPS {
        t!(h, k.process_one_timer_command(bb(u64::from(u32::MAX))));
        k.switch_context();
        t!(h, k.timer_change_period(bb(tm), bb(50), bb(5)));
        k.switch_context();
        t!(h, k.process_one_timer_command(bb(u64::from(u32::MAX))));
        t!(h, k.timer_pend_function_call(3, bb(1), bb(2), 0));
        t!(h, k.process_one_timer_command(0));
        t!(h, k.timer_stop_from_isr(bb(tm)));
        t!(h, k.process_one_timer_command(0));
    }
    state(k, h)
}

/// Create, start, delete; and a command queue filled to its refusal.
#[inline(never)]
fn timer_churn(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let keep = need(k.timer_create("keep", 9, true, 0, 0));
    let mut h = 0;
    for _ in 0..LAPS {
        let tm = need(k.timer_create(bb("churn"), bb(20), false, 1, 2));
        t!(h, k.timer_set_id(tm, bb(5)));
        t!(h, k.timer_id(tm));
        t!(h, k.timer_start(tm, 0));
        t!(h, k.timer_delete(tm, 0));
        for _ in 0..9 {
            t!(h, k.timer_reset(bb(keep), bb(0)));
        }
        while let Ok(Wait::Ready(true)) = k.process_one_timer_command(0) {
            h = mix(h, 1);
        }
    }
    state(k, h)
}

// --------------------------------------------------------------- queue sets --

/// A queue and a semaphore in a set; send, select, take, nobody blocked.
#[inline(never)]
fn set_poll(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let set = need(k.queue_create_set(6));
    let q = need(k.queue_create(4));
    let s = need(k.semaphore_create_counting(2, 0));
    let mut h = 0;
    t!(h, k.queue_add_to_set(q, set));
    t!(h, k.queue_add_to_set(s, set));
    for lap in 0..LAPS {
        t!(h, k.queue_send(bb(q), bb(u64::from(lap)), bb(0)));
        t!(h, k.semaphore_give(bb(s)));
        t!(h, k.queue_select_from_set(bb(set), bb(0)));
        t!(h, k.queue_receive(bb(q), bb(0)));
        t!(h, k.queue_select_from_set(bb(set), bb(0)));
        t!(h, k.semaphore_take(bb(s), bb(0)));
        t!(h, k.queue_select_from_set(bb(set), bb(0)));
    }
    state(k, h)
}

/// A task blocked on the set, woken by a member's send, from a task and from
/// an interrupt.
#[inline(never)]
fn set_wake(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let set = need(k.queue_create_set(4));
    let q = need(k.queue_create(4));
    let mut h = 0;
    t!(h, k.queue_add_to_set(q, set));
    for lap in 0..LAPS {
        t!(h, k.queue_select_from_set(bb(set), bb(60)));
        k.switch_context();
        if lap & 1 == 0 {
            t!(h, k.queue_send(bb(q), bb(5), bb(0)));
        } else {
            t!(h, k.queue_send_from_isr(bb(q), bb(6)));
        }
        k.switch_context();
        t!(h, k.queue_select_from_set(bb(set), bb(60)));
        t!(h, k.queue_receive_from_isr(bb(q)));
    }
    state(k, h)
}

/// Membership changes, refusals, overwrites and create/delete.
#[inline(never)]
fn set_admin(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let set = need(k.queue_create_set(4));
    let q = need(k.queue_create(1));
    let mut h = 0;
    for _ in 0..LAPS {
        t!(h, k.queue_add_to_set(bb(q), bb(set)));
        t!(h, k.queue_add_to_set(bb(q), bb(set)));
        t!(h, k.queue_overwrite(bb(q), bb(3)));
        t!(h, k.queue_overwrite(bb(q), bb(4)));
        t!(h, k.queue_remove_from_set(bb(q), bb(set)));
        t!(h, k.queue_select_from_set_from_isr(bb(set)));
        t!(h, k.queue_receive(bb(q), 0));
        t!(h, k.queue_remove_from_set(bb(q), bb(set)));
        let d = need(k.queue_create(bb(7)));
        t!(h, k.queue_send(d, 1, 0));
        t!(h, k.queue_reset(d));
        t!(h, k.queue_delete(d));
    }
    state(k, h)
}

// ------------------------------------------------------ queues and mutexes --

/// Send and receive with nobody waiting, a peek, a full queue, an empty one.
#[inline(never)]
fn queue_poll(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let q = need(k.queue_create(2));
    let mut h = 0;
    for lap in 0..LAPS {
        t!(h, k.queue_send(bb(q), bb(u64::from(lap)), bb(0)));
        t!(h, k.queue_send(bb(q), bb(2), bb(0)));
        t!(h, k.queue_send(bb(q), bb(3), bb(0)));
        t!(h, k.queue_peek(bb(q), bb(0)));
        t!(h, k.queue_receive(bb(q), bb(0)));
        t!(h, k.queue_receive(bb(q), bb(0)));
        t!(h, k.queue_receive(bb(q), bb(0)));
    }
    state(k, h)
}

/// A receiver blocks, a sender wakes it.
#[inline(never)]
fn queue_wake(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let q = need(k.queue_create(2));
    let mut h = 0;
    for _ in 0..LAPS {
        t!(h, k.queue_receive(bb(q), bb(10)));
        k.switch_context();
        t!(h, k.queue_send(bb(q), bb(7), bb(0)));
        k.switch_context();
        t!(h, k.queue_receive(bb(q), bb(0)));
    }
    state(k, h)
}

/// The lower task holds a mutex the higher wants: inherit, give, disinherit.
#[inline(never)]
fn mutex_inherit(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let m = need(k.mutex_create());
    let r = need(k.mutex_create_recursive());
    let mut h = 0;
    for _ in 0..LAPS {
        t!(h, k.mutex_take_recursive(bb(r), bb(0)));
        t!(h, k.mutex_take_recursive(bb(r), bb(0)));
        t!(h, k.mutex_give_recursive(bb(r)));
        t!(h, k.mutex_give_recursive(bb(r)));
        t!(h, k.delay(bb(1)));
        k.switch_context();
        t!(h, k.semaphore_take(bb(m), bb(0)));
        t!(h, k.increment_tick());
        k.switch_context();
        t!(h, k.semaphore_take(bb(m), bb(90)));
        k.switch_context();
        t!(h, k.semaphore_give(bb(m)));
        k.switch_context();
        t!(h, k.semaphore_take(bb(m), bb(90)));
        t!(h, k.semaphore_give(bb(m)));
    }
    state(k, h)
}

// -------------------------------------------------------- tasks and delays --

/// Create and delete another task, never run.
#[inline(never)]
fn task_churn(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let mut h = 0;
    for lap in 0..LAPS {
        let x = need(k.create_task(bb("churn"), bb(1 + (lap as u8 & 1))));
        t!(h, k.task_state_get(x));
        t!(h, k.task_delete(Some(x)));
    }
    state(k, h)
}
impl Tally for rusty_rtos_kernel_core::TaskState {
    fn tally(self) -> u32 {
        self as u32
    }
}

/// A higher task is created, blocks on a queue, is deleted there; another
/// deletes itself and the idle pass reaps it.
#[inline(never)]
fn task_exit(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let q = need(k.queue_create(1));
    let mut h = 0;
    for _ in 0..LAPS {
        let x = need(k.create_task(bb("a long enough name"), bb(4)));
        k.switch_context();
        t!(h, k.queue_receive(bb(q), bb(77)));
        k.switch_context();
        t!(h, k.task_delete(Some(x)));
        let _ = need(k.create_task(bb("y"), bb(4)));
        k.switch_context();
        t!(h, k.task_delete(None));
        k.switch_context();
        k.check_tasks_waiting_termination();
        k.check_tasks_waiting_termination();
    }
    state(k, h)
}

/// Suspend and resume, priorities up and down, a delay aborted.
#[inline(never)]
fn task_control(b: &mut Bed) -> u64 {
    let (k, hi, lo) = (&mut b.k, b.hi, b.lo);
    let mut h = 0;
    for _ in 0..LAPS {
        t!(h, k.suspend(Some(bb(lo))));
        t!(h, k.task_state_get(bb(lo)));
        t!(h, k.resume(bb(lo)));
        t!(h, k.set_priority(Some(bb(lo)), bb(1)));
        t!(h, k.set_priority(Some(bb(lo)), bb(2)));
        t!(h, k.set_priority(None, bb(4)));
        t!(h, k.set_priority(None, bb(3)));
        t!(h, k.task_priority_get(Some(bb(lo))));
        t!(h, k.delay(bb(100)));
        k.switch_context();
        t!(h, k.abort_delay(bb(hi)));
        k.switch_context();
        t!(h, k.abort_delay(bb(lo)));
    }
    state(k, h)
}

/// One task sleeping a tick at a time.
#[inline(never)]
fn delay_one(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let mut h = 0;
    for _ in 0..LAPS {
        t!(h, k.delay(bb(1)));
        k.switch_context();
        if k.increment_tick() {
            k.switch_context();
        }
    }
    state(k, h)
}

/// Five periodic tasks at different rates: wakes in batches, inserts out of
/// order, ticks with nothing due.
#[inline(never)]
fn delay_rates(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let mut w = [TaskHandle::NULL; 4];
    let mut last = [0u64; 4];
    for w in w.iter_mut() {
        *w = need(k.create_task("p", 4));
    }
    k.switch_context();
    let mut h = 0;
    for _ in 0..LAPS {
        while let Some(i) = w.iter().position(|&x| x == k.current()) {
            t!(h, k.delay_until(&mut last[i], bb(9 - 2 * i as u64)));
            k.switch_context();
        }
        t!(h, k.increment_tick());
        k.switch_context();
    }
    state(k, h)
}

/// Interrupt wakes under a suspended scheduler, and ticks pended meanwhile.
#[inline(never)]
fn suspended_wakes(b: &mut Bed) -> u64 {
    let (k, hi) = (&mut b.k, b.hi);
    let q = need(k.queue_create(1));
    let mut h = 0;
    for lap in 0..LAPS {
        if lap & 1 == 0 {
            t!(h, k.queue_receive(bb(q), bb(90)));
        } else {
            t!(h, k.notify_take(0, true, bb(90)));
        }
        k.switch_context();
        k.suspend_all();
        if lap & 1 == 0 {
            t!(h, k.queue_send_from_isr(bb(q), bb(1)));
        } else {
            t!(h, k.notify_from_isr(bb(hi), 0, 1, Act::Overwrite));
        }
        t!(h, k.increment_tick());
        t!(h, k.increment_tick());
        t!(h, k.resume_all());
        k.switch_context();
        if lap & 1 == 0 {
            t!(h, k.queue_receive(bb(q), bb(90)));
        } else {
            t!(h, k.notify_take(0, true, bb(90)));
        }
    }
    state(k, h)
}

/// Ticks and switches with two tasks sharing a priority, sleepers in the list.
#[inline(never)]
fn tick_switch(b: &mut Bed) -> u64 {
    let k = &mut b.k;
    let mut h = 0;
    for _ in 0..LAPS {
        t!(h, k.increment_tick());
        k.switch_context();
        t!(h, k.increment_tick());
        t!(h, k.resume_pending());
    }
    state(k, h)
}

// ----------------------------------------------------------------- two cores --

struct Pair {
    k: S,
    a: TaskHandle,
    b: TaskHandle,
}

#[inline(always)]
fn on(k: &mut S, core: u8) {
    k.port().core.set(core);
}

#[inline(always)]
fn sw(k: &mut S, core: u8) {
    on(k, core);
    k.switch_context();
}

/// `a` (4) on core 0, `b` (3) on core 1, one more ready at 3 and one at 2.
#[inline(never)]
fn pair() -> Pair {
    let mut k = need(S::new(Duo::default(), NoTrace));
    let a = need(k.create_task("a", 4));
    let b = need(k.create_task("b", 3));
    let _ = need(k.create_task("c", 3));
    let _ = need(k.create_task("d", 2));
    let s = need(k.start_scheduler());
    need(k.suspend(Some(s.timer)));
    sw(&mut k, 0);
    sw(&mut k, 1);
    if k.current_on(0) != a || k.current_on(1) != b {
        panic!()
    }
    let _ = k.take_core_yields();
    Pair { k, a, b }
}

/// Core 0's task waits for a notification that core 1's sends.
#[inline(never)]
fn smp_notify(p: &mut Pair) -> u64 {
    let (k, a) = (&mut p.k, p.a);
    let mut h = 0;
    for _ in 0..LAPS {
        on(k, 0);
        t!(h, k.notify_take(bb(0), true, bb(50)));
        sw(k, 0);
        on(k, 1);
        t!(h, k.notify(bb(a), bb(0), 0, Act::Increment));
        t!(h, k.take_core_yields());
        sw(k, 0);
        sw(k, 1);
        on(k, 0);
        if k.current_on(0) != a {
            on(k, 1);
        }
        t!(h, k.notify_take(bb(0), true, bb(50)));
        // Back to `a` on core 0.
        sw(k, 1);
        sw(k, 0);
        t!(h, k.take_core_yields());
    }
    let _ = p.b;
    state(k, h)
}

/// A queue between the cores, both sides running, and a blocked receiver.
#[inline(never)]
fn smp_queue(p: &mut Pair) -> u64 {
    let k = &mut p.k;
    on(k, 0);
    let q = need(k.queue_create(4));
    let mut h = 0;
    for _ in 0..LAPS {
        on(k, 0);
        t!(h, k.queue_send(bb(q), bb(1), bb(0)));
        on(k, 1);
        t!(h, k.queue_receive(bb(q), bb(0)));
        on(k, 0);
        t!(h, k.queue_receive(bb(q), bb(50)));
        sw(k, 0);
        on(k, 1);
        t!(h, k.queue_send(bb(q), bb(2), bb(0)));
        t!(h, k.take_core_yields());
        sw(k, 1);
        sw(k, 0);
        on(k, if k.current_on(0) == p.a { 0 } else { 1 });
        t!(h, k.queue_receive(bb(q), bb(0)));
        sw(k, 1);
        sw(k, 0);
    }
    state(k, h)
}

/// The tick with time slicing on two cores, and one task's short delays.
#[inline(never)]
fn smp_tick(p: &mut Pair) -> u64 {
    let k = &mut p.k;
    let mut h = 0;
    for lap in 0..LAPS {
        on(k, 0);
        if lap & 3 == 0 {
            t!(h, k.delay(bb(2)));
            sw(k, 0);
        }
        on(k, 0);
        t!(h, k.increment_tick());
        t!(h, k.take_core_yields());
        sw(k, 1);
        sw(k, 0);
    }
    state(k, h)
}

/// Priorities and suspension across the cores.
#[inline(never)]
fn smp_control(p: &mut Pair) -> u64 {
    let (k, b) = (&mut p.k, p.b);
    let mut h = 0;
    for _ in 0..LAPS {
        on(k, 0);
        t!(h, k.set_priority(Some(bb(b)), bb(1)));
        t!(h, k.take_core_yields());
        sw(k, 1);
        on(k, 0);
        t!(h, k.set_priority(Some(bb(b)), bb(4)));
        t!(h, k.take_core_yields());
        sw(k, 1);
        on(k, 0);
        t!(h, k.suspend(Some(bb(b))));
        t!(h, k.take_core_yields());
        sw(k, 1);
        on(k, 0);
        t!(h, k.resume(bb(b)));
        t!(h, k.take_core_yields());
        sw(k, 1);
        t!(h, k.set_priority(Some(bb(b)), bb(3)));
        sw(k, 1);
    }
    state(k, h)
}

#[riscv_rt::entry]
fn main() -> ! {
    macro_rules! one {
        ($f:ident) => {{
            let mut b = bed();
            row(stringify!($f), || $f(&mut b));
        }};
        ($f:ident, $name:literal, sleepers) => {{
            let mut b = bed();
            sleepers(&mut b);
            row($name, || $f(&mut b));
        }};
    }
    macro_rules! two {
        ($f:ident) => {{
            let mut p = pair();
            row(stringify!($f), || $f(&mut p));
        }};
    }
    one!(notify_give_take);
    one!(notify_wake);
    one!(notify_bits, "notify_bits", sleepers);
    one!(notify_timeout);
    one!(stream_short);
    one!(stream_mixed);
    one!(message_roundtrip);
    one!(stream_reader_wake);
    one!(stream_writer_wake, "stream_writer_wake", sleepers);
    one!(group_flags);
    one!(group_wake);
    one!(group_crowd);
    one!(group_sync, "group_sync", sleepers);
    one!(timer_commands);
    one!(timer_wheel);
    one!(timer_daemon_wake);
    one!(timer_churn);
    one!(set_poll);
    one!(set_wake);
    one!(set_admin);
    one!(queue_poll);
    one!(queue_wake);
    one!(mutex_inherit);
    one!(task_churn);
    one!(task_exit, "task_exit", sleepers);
    one!(task_control, "task_control", sleepers);
    one!(delay_one);
    one!(delay_rates);
    one!(suspended_wakes);
    one!(tick_switch, "tick_switch", sleepers);
    two!(smp_notify);
    two!(smp_queue);
    two!(smp_tick);
    two!(smp_control);
    pass()
}

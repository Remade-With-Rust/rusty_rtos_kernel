# rusty_rtos_kernel — the ledger

Every number this package claims, with the run that produced it. A row
without a method is not a number. Counters before clocks; an external oracle
before a self-metric; the method line names the machine, the pinning, the arm
order and the null-arm floor for anything timed.

## Where the first instrument did not look (2026-12-24)

`bench/rv32-ir`: 34 rows over notifications, stream and message buffers,
event groups, timers and the daemon, queue sets, mutexes, task create and
delete, delays, suspension and two cores. "Before" is the tree with that
day's first seven fixes and no optimisation; "after" is the tree with
everything below and all nine fixes in it.

| row | before | after | |
|---|---|---|---|
| `timer_wheel` | 235,080 | 178,316 | **-24.1%** |
| `task_churn` | 160,664 | 124,464 | **-22.5%** |
| `task_exit` | 534,461 | 455,461 | **-14.8%** |
| `message_roundtrip` | 341,840 | 302,374 | **-11.5%** |
| `stream_short` | 126,200 | 112,269 | **-11.0%** |
| `group_sync` | 328,008 | 298,205 | -9.1% |
| `timer_commands` | 331,213 | 302,813 | -8.6% |
| `stream_writer_wake` | 498,303 | 455,499 | -8.6% |
| `group_flags` | 81,284 | 74,886 | -7.9% |
| `timer_churn` | 1,168,401 | 1,076,601 | -7.9% |
| `notify_give_take` | 34,867 | 32,267 | -7.5% |
| `smp_control` | 366,031 | 339,631 | -7.2% |
| `smp_notify` | 237,995 | 222,796 | -6.4% |
| `smp_tick` | 85,629 | 80,428 | -6.1% |
| `timer_daemon_wake` | 401,178 | 383,575 | -4.4% |
| `stream_reader_wake` | 268,312 | 258,243 | -3.8% |
| `notify_bits` | 215,186 | 208,586 | -3.1% |
| `smp_queue` | 341,861 | 331,660 | -3.0% |
| `notify_timeout` | 139,676 | 135,876 | -2.7% |
| `notify_wake` | 125,882 | 122,882 | -2.4% |
| `stream_mixed` | 486,117 | 478,364 | -1.6% |
| `delay_one` | 82,473 | 81,273 | -1.5% |
| `delay_rates` | 77,428 | 76,474 | -1.2% |
| `suspended_wakes` | 215,172 | 213,372 | -0.8% |
| `mutex_inherit` | 479,928 | 478,728 | -0.3% |
| `task_control` | 338,582 | 337,982 | -0.2% |
| `group_wake` | 145,895 | 147,901 | +1.4% |
| `group_crowd` | 842,808 | 845,408 | +0.3% |
| `set_poll`, `set_wake`, `set_admin`, `queue_poll`, `queue_wake`, `tick_switch` | | | unchanged |

`group_wake` and `group_crowd` pay for `group_flags`: a set that finds a
waiter now makes one more call.

### What each win was

One commit each; the figure is the row it moved most.

| vein | change | row | |
|---|---|---|---|
| task | a deleted task's slot is freed, not blanked | `task_churn` | -22.5% |
| task | the reaper stops at the last task waiting | `task_exit` | -0.4% |
| notifications | a take or wait that finds its answer pays no frame | `notify_give_take` | -6.9% |
| notifications | the woken task's priority is read with its notification | `notify_give_take` | -3.1% |
| notifications | a wait reads and clears its slot in one resolve | `notify_bits` | -0.4% |
| events | a set that finds nobody waiting pays no frame for the walk | `group_flags` | -7.9% |
| events | the waiter's priority is read before the lists move it | `group_wake` | -0.5% |
| suspension | `resume_all` answers "nothing left behind" without a frame | `stream_short` | -1.9% |
| suspension | the pending-ready drain reads the priority once | `suspended_wakes` | -0.7% |
| streams | under sixteen bytes, copied by the bits of the length | `stream_short` | -8.3% |
| streams | a message's length is read as one word | `stream_short` | -1.1% |
| streams | and written as one | `message_roundtrip` | -4.4% |
| timers | a fire reads the name only for a sink that wants it | `timer_wheel` | -21.7% |
| timers | the period is read only when the expiry has passed | `timer_wheel` | -1.9% |
| timers | the daemon reads its message from the ring | `timer_commands` | -2.5% |
| timers | the message ring wraps on a compare | `timer_commands` | -0.9% |
| timers | a command the queue has room for keeps nothing for a retry | `timer_commands` | -4.0% |
| two cores | `set_priority` reads its task once | `smp_control` | -4.3% |
| two cores | a switch knows its own task without indexing | `smp_tick` | -2.1% |
| two cores | the items the cores hold are kept as words | `smp_tick` | -3.2% |

Two shapes did most of it. The waiting half goes out of line and answers the
caller's own type, so the call is a jump and the ready half saves nothing.
And a field is read before the list edits and carried, because LLVM cannot
prove the TCB unchanged after them.

### Refuted, with what it measured

| tried | result |
|---|---|
| task: the name built in the value `Name::new` returns | `task_churn` +20.09%, `timer_churn` +1.93% |
| task: a default name in the TCB, the real one written into the slot | `task_churn` +2.41% |
| task: `task_delete` without its container tests | 0 |
| suspension: the owed half called in every in-line copy | `group_wake` +3.03%, `group_flags` +1.72% |
| suspension: only the ticks and the pending list out of line | `suspended_wakes` +0.93% |
| suspension: the event group calls `resume_all` | `group_flags` +11.32% |
| suspension: the in-line copy in two halves | `group_wake` +2.21%, `queue_wake` +0.51% |
| events: the bits set in the resolve that finds the group | 0 |
| events: the list id handed over | `group_wake` +2.07% |
| events: `resume_all` called after the walk | `group_wake` +4.69% |
| events: the blocking half of the wait out of line | `group_wake` +1.89%, `group_crowd` +1.4%, `group_flags` 0 |
| streams: both copy arms behind one call | `stream_mixed` +1.05% |
| control: `abort_delay` carries the priority | `task_control` -0.06%, below the bar |
| control: `set_priority` hands it to the ready list | `task_control` +1.01%; through a shared copy, +2.13% |
| two cores: the null test beside the core's own item | `smp_tick` +5.54% |
| two cores: that test behind `running` | `smp_tick` +1.77% |
| two cores: that case in a cold function | `smp_tick` +0.53% |

Queue sets, the plain queue and the one-core tick were counted and not
mined: `wake_due_tasks` and `add_current_task_to_delayed_list` already carry
what they read, and nothing was tried on the set path.

### Not fixed, and why

- `semaphore_give` of a mutex by a task that does not hold it is still
  accepted. The C asserts it away; refusing it changes what a caller sees.
- `typed::Mutex::with` answers `None` both for a timeout and for a call that
  blocked. Its doc says so now; telling them apart needs another return type.
- `task_delete` has no Kani harness.

### What the fixes cost

| fix | cost |
|---|---|
| a timer command never carries an abandoned command's value | 9 a command |
| a deleted stream-buffer waiter does not leave the scheduler suspended | 0 |
| a stream buffer the arena refuses gives its bytes back | 1 a create |
| a queue whose set was deleted does not leave a section open | `set_admin` +0.89% |
| an interrupt's event-group call cannot land in another group | `group_sync` +0.06% |
| a `system!` kernel can start its scheduler after `build()` | 0 |
| no call leaves a list item where the next one trips on it | `notify_give_take` +3.56% |
| a one-core cooperative kernel does not switch on a wake | 0 |
| notifications under suspension are readied in the order they came | 4 a notification |

**Method.** rv32imac, `-O2`, no LTO, one codegen unit, the kernel with
`NoTrace`; `qemu-system-riscv32 -icount shift=0`, `minstret` read around each
row. The same binary gives the same count every time, so a difference is a
result; an anchor beside each row hashes what the row computed, and none
moved. Every commit on the branch was rebuilt and measured again at the end,
from a clean checkout, and every figure above and in the commit bodies came
back the same. A build whose sink emits lines pays more than these rows say.
Counts, not time. Behaviour is held by the committed
C-oracle traces and by the demo corpus, one core and two.

## Conformance against the C kernel (2026-09-09, K1)

| scenario | lines identical at 100,000 ticks | ticks | yields | exits |
|---|---|---|---|---|
| `dynamic` | 1,219,231 | 100000 | 179588 | 1066689 |
| `PollQ` | 117,417 | 100051 | 2056 | 105608 |
| `BlockQ` | 1,344,460 | 100011 | 195466 | 1282272 |
| `semtest` | 1,503,634 | 100000 | 64837 | 1163649 |
| `countsem` | 966,326 | 100000 | 21001 | 1280002 |
| `recmutex` | 1,385,862 | 100000 | 40923 | 1068657 |
| `blocktim` | 131,384 | 100062 | 4505 | 114313 |
| `QPeek` | 486,871 | 100000 | 88964 | 414030 |
| `GenQTest` | 1,253,579 | 100000 | 150435 | 1299809 |
| **all nine** | **8,408,764** | equal on both sides | equal | equal |

| gate | result | method |
|---|---|---|
| scenarios covered | **9 of 9** | the K1 corpus complete |
| the gate | `kairos conform --all --ticks 100000` from the umbrella | runs this kernel through `rusty_rtos_demo`'s sim and the instrumented C kernel (FreeRTOS-Kernel V11.3.1 @ `3a22924e`, Posix port under the sim-contract-v1 patch), and compares line for line, failing at the first difference. The verdict line is compared with the rest |
| counters | ticks, yields, exits and line counts equal on both sides, every scenario | the harness's `KAIROS_RESULT` line, from the patched C port's counters and from `SimPort`'s |
| the same nine at 2000 ticks | identical | `kairos conform --all`; pinned as a regression in `rusty_rtos_demo/crates/rusty_rtos_demo-core/tests/conformance.rs` (counters, byte count and an FNV-1a/64 digest of the C kernel's own trace file), so drift fails without a C toolchain |

An outermost critical-section exit is sim time (`ORACLES.md`, contract v1),
so agreeing on the trace means agreeing on *when* a decision was made, not
only on what it was.

## Conformance against the C kernel (2026-09-09, K2)

| gate | result | method |
|---|---|---|
| scenarios covered | **16** through `rusty_rtos_demo`, 12,808,722 lines identical at 100,000 ticks | `kairos conform --all --ticks 100000` |
| subsystems added since K1 | the whole `FromISR` surface, queue sets with real `cTxLock`/`cRxLock` counts, task notifications, stream and message buffers over a byte arena with a free list, software timers with the daemon task, event groups, and `sbSEND_COMPLETED` as a hook an application can replace | each proved by the scenario that exercises it, not by a unit test |
| no-panic gate | **passed** | `tests/no_panic.rs`: 64 kernels, 4,000 arbitrary calls each over the whole public surface, with handles from other arenas, handles from nowhere and stale handles. It asserts the calls landed — the run must trace more than 100,000 lines |
| Miri | green over all sixteen corpus scenarios | `cargo +nightly miri test --workspace` in `rusty_rtos_demo`, 891.8 s (2026-09-09) |

## The build fact (2026-09-09)

| gate | result | method |
|---|---|---|
| `cargo test --workspace` | 4 tests pass | the `Name` truncation tests; the scheduler's own tests are the conformance run above, which needs the corpus and therefore lives in `rusty_rtos_demo` |
| `cargo check -p rusty_rtos_kernel-core --no-default-features` and `--features alloc` on `thumbv7em-none-eabihf`, `thumbv8m.main-none-eabihf`, `riscv32imac-unknown-none-elf`, `riscv32imafc-unknown-none-elf` | all 8 rungs pass | `kairos check rusty_rtos_kernel --fmt --clippy --test --deny`, exit 0 |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean | same run, under the workspace lint policy: `unsafe_code` denied, `unwrap`/`expect`/`panic`/`todo`/`unimplemented` denied, `indexing_slicing` + `arithmetic_side_effects` warned under `-D warnings` |
| `cargo deny check` | advisories ok, bans ok, licenses ok, sources ok | same run |
| Miri | green | `cargo +nightly miri test --workspace`, miri 0.1.0 of 2026-09-08. The scheduler itself is put through the interpreter by `rusty_rtos_demo`'s corpus run, which covers all nine scenarios |

No speed number, no size number: nothing here has been timed or sized, and
nothing has run on a chip. The arena-and-list cost row the family plan asks
for needs a measurement arm that does not exist yet; it lands with the first
silicon (K3).

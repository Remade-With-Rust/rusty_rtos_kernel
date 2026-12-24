//! The bracket: retired instructions (`minstret`) around one closure.
//!
//! Under `-icount shift=0` the count is exact, so ONE run is the verdict. Each
//! row prints an ANCHOR beside its count: a tally of the work done, which must
//! not move when only the code changed.

use riscv_semihosting::hprintln;

#[inline(always)]
fn minstret() -> u32 {
    let v: u32;
    // SAFETY: reads a counter CSR; no memory is touched. No `nomem`, so the
    // compiler may not move the measured loads and stores across it.
    unsafe { core::arch::asm!("csrr {0}, minstret", out(reg) v, options(nostack)) };
    v
}

/// Run `work` once inside the bracket and print its row.
#[inline(never)]
pub fn row(name: &str, mut work: impl FnMut() -> u64) {
    let a = minstret();
    let anchor = core::hint::black_box(work());
    let b = minstret();
    hprintln!("ROW {} ir={} anchor={:#x}", name, b.wrapping_sub(a), anchor);
}

/// Fold a value into an anchor (FNV-1a over the eight bytes).
#[inline(always)]
#[allow(dead_code)]
pub fn fold(h: u64, v: u64) -> u64 {
    (h ^ v).wrapping_mul(0x0000_0100_0000_01b3)
}

pub fn pass() -> ! {
    hprintln!("RESULT: PASS");
    riscv_semihosting::debug::exit(riscv_semihosting::debug::EXIT_SUCCESS);
    loop {}
}

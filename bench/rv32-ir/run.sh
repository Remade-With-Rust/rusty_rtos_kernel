#!/bin/sh
# Exact rv32 instruction rows.  ./run.sh          print ROW lines
#                               ./run.sh census [row]   per-function self counts
# Native Windows/Linux QEMU; no WSL. Exits non-zero on a failed build, a stale
# binary, or a run that did not reach RESULT: PASS.
set -u
cd "$(dirname "$0")" || exit 1
MODE=${1:-rows}; PICK=${2:-}
FEAT=; TD=${CARGO_TARGET_DIR:-target}; [ "$MODE" = census ] && { FEAT="--features tiny"; }
P() { cygpath -m "$1" 2>/dev/null || echo "$1"; }
BIN=$TD/riscv32imac-unknown-none-elf/release/rv32-ir
rm -f "$BIN"
cargo build --release -q $FEAT || { echo "BUILD FAILED"; exit 1; }
[ -f "$BIN" ] || { echo "NO BINARY at $BIN"; exit 1; }
Q="qemu-system-riscv32 -machine virt -cpu rv32 -nographic -monitor none -semihosting-config enable=on,target=native -bios none -icount shift=0"
if [ "$MODE" = census ]; then
  LOG=$TD/census.log; rm -f "$LOG"
  timeout 50 $Q -d in_asm,exec,nochain -D "$(P "$LOG")" -kernel "$(P "$BIN")" > "$TD/census.out" 2>/dev/null </dev/null
  grep -q "RESULT: PASS" "$TD/census.out" || { cat "$TD/census.out"; echo "RUN FAILED"; exit 1; }
  OBJ=$(ls "$HOME"/.rustup/toolchains/*/lib/rustlib/*/bin/llvm-objdump* 2>/dev/null | head -1)
  "$OBJ" -d -C -l --no-show-raw-insn "$(P "$BIN")" > "$TD/census.dis" || exit 1
  python "$(dirname "$0")/census.py" "$(P "$LOG")" "$(P "$TD/census.dis")" "$(P "$TD/census.out")" $PICK
else
  OUT=$(timeout 50 $Q -kernel "$(P "$BIN")" 2>/dev/null </dev/null)
  echo "$OUT"; case "$OUT" in *"RESULT: PASS"*) ;; *) echo "RUN FAILED"; exit 1;; esac
fi

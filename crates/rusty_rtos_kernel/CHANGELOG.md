# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.7](https://github.com/Remade-With-Rust/rusty_rtos_kernel/compare/rusty_rtos_kernel-v0.3.6...rusty_rtos_kernel-v0.3.7) - 2026-12-29

### Other

- 1,830 active installs
- 1,801 active installs

## [0.3.6](https://github.com/Remade-With-Rust/rusty_rtos_kernel/compare/rusty_rtos_kernel-v0.3.5...rusty_rtos_kernel-v0.3.6) - 2026-12-26

### Fixed

- a task deleted before its create finished left a critical section open ([#14](https://github.com/Remade-With-Rust/rusty_rtos_kernel/pull/14))

## [0.3.5](https://github.com/Remade-With-Rust/rusty_rtos_kernel/compare/rusty_rtos_kernel-v0.3.4...rusty_rtos_kernel-v0.3.5) - 2026-12-26

### Other

- notifications, streams, events, timers and two cores in fewer instructions, and nine fixes ([#13](https://github.com/Remade-With-Rust/rusty_rtos_kernel/pull/13))
- **Check code that builds the deferred event-group call by hand:** its first parameter is
  now the whole handle (`to_raw()`), not the slot number (`index()`). A hook that passes its
  parameters through needs no change.
- 1,528 active installs
- 1,500 active installs

## [0.3.4](https://github.com/Remade-With-Rust/rusty_rtos_kernel/compare/rusty_rtos_kernel-v0.3.3...rusty_rtos_kernel-v0.3.4) - 2026-11-23

### Other

- 1,129 active installs
- 1,064 active installs
- 991 active installs
- 919 active installs
- 870 active installs

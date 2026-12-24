# jh7110_clock_and_reset_devices

[![check](https://github.com/partsfoundry/jh7110_clock_and_reset_devices/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/partsfoundry/jh7110_clock_and_reset_devices/actions/workflows/ci.yml?query=branch%3Amain)
[![proofs](https://github.com/partsfoundry/jh7110_clock_and_reset_devices/actions/workflows/proofs.yml/badge.svg?branch=main)](https://github.com/partsfoundry/jh7110_clock_and_reset_devices/actions/workflows/proofs.yml?query=branch%3Amain)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](https://github.com/partsfoundry/jh7110_clock_and_reset_devices#license)
[![minimum Rust version](https://img.shields.io/badge/rust-1.88%2B-blue.svg)](https://github.com/partsfoundry/jh7110_clock_and_reset_devices/blob/main/Cargo.toml)

Which StarFive JH7110 clocks and resets each device needs, and the walk that brings one device up.
The table finds a device by the physical address its own registers start at. The crate is `no_std`,
with no unsafe code and no pointer: every read and store goes through a `Registers` the caller
implements.

It covers eight devices:

- the true random number generator (TRNG);
- both gigabit media access controllers (GMAC);
- both Secure Digital (SD) and Multi-Media Card (MMC) controllers;
- I2C5, the bus to the power management integrated circuit (PMIC);
- the pulse-width-modulation audio converter;
- the direct memory access (DMA) engine that feeds it.

Their words sit in three domains: the system top group (STG), system (SYS) and always-on windows. A
rate also reads the phase-locked loop (PLL) words of the SYS syscon.

A clock and reset server holds the chip's shared windows and acts for one device at a time.
`Device::at` turns a register base into the device. The device's methods touch its own clocks and
resets alone.

`Device::bring_up` takes every step. It answers `Ok(Counts)` when every clock runs, every reset
releases and the walk refuses no step. Otherwise it answers `BringUpError`, which carries the
`Counts`.

## EXAMPLES

```rust
use jh7110_clock_and_reset_devices::{Device, DEVICES, Part};

// The TRNG's register base, as the device tree's `reg` gives it.
let trng = Device::at(0x1600_c000).expect("the TRNG is in the table");
assert!(matches!(trng.parts, [Part::SystemTopGroup(_)]));
assert!(trng.rated_clock.is_none());

// A base the table does not hold is no device, and an index past the device's own is no clock.
assert!(Device::at(0x1000_0000).is_none());
assert!(trng.clock(u8::MAX).is_none());
assert_eq!(DEVICES.len(), 8);
```

A bring-up that leaves a clock gated or a reset held is an error, and its counts say how far the
walk got:

```rust
use jh7110_clock_and_reset_devices::{Device, Registers, WindowName};

/// Windows that drop every store and read zero, as a gated block does.
struct Dead;

impl Registers for Dead {
    fn is_held(&self, _window: WindowName) -> bool {
        true
    }
    fn read(&mut self, _window: WindowName, _offset: u32) -> u32 {
        0
    }
    fn write(&mut self, _window: WindowName, _offset: u32, _value: u32) {}
}

let trng = Device::at(0x1600_c000).expect("the TRNG is in the table");
let error = trng.bring_up(&mut Dead, 1000).expect_err("no clock runs");
assert_eq!(error.counts.clocks_in_plan, 2);
assert_eq!(error.counts.clocks_running, 0);
```

## What is proven

Host tests drive every device's walk against arrays that behave as the silicon does. They cover
clocks before resets across domains, idempotence, an address that names no device and an index past
the device's own. They also cover no store outside the device's own words, and every set-rate
refusal. Nothing has run on silicon.

Kani proves four properties for every device in the table. A device's walk stores only to that
device's own words. For an index past the device's own clocks or resets, `Device::clock` and
`Device::reset` answer `None`. `Device::read_clock` and `Device::read_reset` refuse that index with
an error naming it, and store nothing. A rate is at or below the request, or refused with no store.
A rate is refused, with no store, when `bus_root` selects PLL2 and the PLL2 words name no valid mode
or a feedback divider of zero. That is 35 harnesses: the walk, the rate, the PLL2 refusals, and the
index lookups, one harness per lookup and per device. Each carries a falsification patch under
`falsifications/`.

## Building and testing

```sh
cargo build
cargo test
rustup target add aarch64-unknown-none-softfloat riscv64imac-unknown-none-elf x86_64-unknown-none
cargo build --target x86_64-unknown-none   # also aarch64-unknown-none-softfloat, riscv64imac-unknown-none-elf
```

The crate has no feature, so you need none. `cargo test` runs the unit tests and the doctests above,
in well under a second. Run `rustup target add` once, before the first bare-metal build; CI builds
the crate for those three targets.

### Running the proofs

The proofs need Kani, which `rustup` does not install. `cargo kani --version` tells whether it is
already present. To install it, once and with network access, run
`cargo install --locked kani-verifier --version 0.68.0`, then `cargo kani setup`, which downloads a
model checker. CI uses version 0.68.0.

Then run `cargo kani` from the crate's directory: it runs all 35 harnesses and reports
`35 successfully verified harnesses, 0 failures, 35 total`. A full run takes about 20 minutes. On the
hosted run at `3aa519c`, `.github/kani-harness-seconds` records the walk at 528 seconds and the first
Ethernet port's two read lookups at 251 and 244 seconds; every other harness takes about a minute or
less. Allow 16 gigabytes of memory for the walk and 12 for each of those two lookups. Run one
harness with `cargo kani --harness <path> --exact`.

A passing run prints two warnings that look alarming. Expect both:

- `warning: use of an unstable feature`, about `#![feature(register_tool)]`, which Kani sets.
- `warning: Found the following unsupported constructs`, which names `caller_location` and
  `foreign function`. No harness reaches either; Kani fails a harness that does.

### Running one falsification patch

Each file in `falsifications/` applies a small defect that turns its harness red. Apply one from the
top directory of a git checkout, confirm the proof fails, then revert it. This one takes seconds:

```sh
git apply falsifications/verification.reset_past_the_devices_own_answers_none_for_the_entropy_source.patch
cargo kani --harness verification::reset_past_the_devices_own_answers_none_for_the_entropy_source --exact
git apply -R falsifications/verification.reset_past_the_devices_own_answers_none_for_the_entropy_source.patch
```

A patch's file name gives its harness: drop `.patch` and change the first `.` to `::`. The failing run
prints `VERIFICATION:- FAILED` and ends with
`Complete - 0 successfully verified harnesses, 1 failures, 1 total.`, and `cargo kani` exits 1. A
patch for one of the three slow harnesses can take as long as its proof.

### Fuzzing

The fuzz target `jh7110_clock_and_reset_devices_operations` drives the table, the lookups,
`Device::bring_up` and `Device::set_rate` with arbitrary inputs. It needs a nightly toolchain and
cargo-fuzz (`cargo install --locked cargo-fuzz`). Bound a run with libFuzzer's `-max_total_time`, in
seconds:

```sh
cargo +nightly fuzz run jh7110_clock_and_reset_devices_operations -- -max_total_time=60
```

A crash input lands in `fuzz/artifacts/`, which git ignores, and the run prints its path.

## BUGS

Each device's plan is a constant, never the device tree's `clocks` and `resets`. Five are
`jh7110_clock_and_reset`'s. Those of `gmac1`, the audio converter and the DMA engine are this
crate's, numbered from Linux's binding headers.

`Device::set_rate` reads a PLL2 pre-divider of zero as 1, as `jh7110_clock_and_reset` does, and does
not refuse it. `Rate::parent_hertz()` then assumes a divider of 1.

`Device::bring_up` writes a clock's parent and does not read it back, so `Ok(Counts)` does not
say that the parent took.

## How it differs from the Linux device drivers

The closest crate on crates.io is `jh7110_clock_and_reset` 0.1.1, which this crate depends on. It
holds the plans of five of these eight devices as constants, with no lookup by address. A reader
otherwise has each device's driver in Linux, which asks for what the device's node in `jh7110.dtsi`
names, the vendor's manual, or a bare volatile write.

This crate answers by the base address: `Device::at` turns the base a node gives into the device, and
the device's methods touch that device's clocks and resets alone, across the three windows. It carries
the order as well, clocks before resets, so no driver repeats it, and it holds eight devices. Read on
2026-12-22, at Linux 7.4; [`docs/compared-crates.toml`](https://github.com/partsfoundry/jh7110_clock_and_reset_devices/blob/main/docs/compared-crates.toml)
holds the dates.

## Minimum Rust version

Rust 1.88. To check it:

```sh
rustup toolchain install 1.88 --target x86_64-unknown-none
cargo +1.88 test
cargo +1.88 build --target x86_64-unknown-none
```

## License

MIT OR Apache-2.0.
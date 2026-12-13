# Stranger run, 2026-12-12

The first run of this repository's stranger test, before the crate's first publication. This page
records what the stranger did, what it found, and what the README now says as a result.

## How it was run

- An agent session that had never seen this repository, its history or any other copy of its
  code. The brief told it only to reach a build, the tests and the proofs from the README, and to write
  down every place the README fails a stranger.
- Its working directory held a fresh clone of `main` from GitHub at `e9ea187`, in an empty
  directory, on a Linux x86_64 host. Every cargo and Kani command ran under a 16 GiB memory cap.
- The answer key was not withheld. The stranger read `docs/stranger-test.md`, including the
  checklist of what the README must name, before it started, so the run graded the README against
  that list rather than discovering the list.
- Beyond the README it read `CONTRIBUTING.md`, `Cargo.toml`, the `check` and `proofs` workflows, a
  search of `src/` for `kani`, and fifteen lines of `src/lib.rs` that a Kani warning quoted. Each is
  a place the README did not answer.
- Kani 0.68.0, the three bare-metal targets and Rust 1.88 were already present, so the run did not
  test the install path.

## Result

| Measure | Outcome |
|---|---|
| Build | passed, `cargo build`, guessed: the README named no command |
| Tests | passed: 22 unit tests and 1 doctest, `cargo test`, guessed |
| Lints and documentation | `cargo clippy --all-targets` and `cargo doc --no-deps` passed |
| Bare metal | `cargo build --target <target>` passed for `aarch64-unknown-none-softfloat`, `riscv64imac-unknown-none-elf` and `x86_64-unknown-none`; the targets came from the `check` workflow, not the README |
| Proofs | `cargo kani` exited 0 in about a second with `No proof harnesses (functions with #[kani::proof]) were found to verify.` The crate has none; [#2](https://github.com/partsfoundry/jh7110_clock_and_reset_devices/issues/2) tracks them |
| One falsification | not possible: no harness, so no patch |
| Minimum Rust version | 1.88 passed every test and the three bare-metal builds, each with one `dead_code` warning that Rust 1.100 does not print; with `-D warnings` the 1.88 build fails |

## Findings, and what changed

1. The README named no build or test command, and did not say whether a test needs a feature. It
   now has a "Building and testing" section: `cargo build`, `cargo test`, and that the crate has no
   feature.
2. It named no bare-metal target and no `rustup target add`. The section now gives the three
   targets CI builds and the `rustup target add` line.
3. It said nothing about installing Kani. "Running the proofs" now gives the install, version
   0.68.0, and `cargo kani setup`.
4. It did not say how long the proofs take or how to run one harness, and the `proofs` badge implied
   there were proofs to run. There are none. "What is proven" now says a model checker has proven no
   property yet and points to
   [#2](https://github.com/partsfoundry/jh7110_clock_and_reset_devices/issues/2); "Running the proofs" says what `cargo kani` prints today and
   how to run one harness once they exist.
5. It did not say what a passing run prints that looks alarming. Kani prints an unstable-feature
   warning and a future-incompatibility warning for each compile-time window check. The README now
   lists both.
6. It did not say how to run and revert a falsification patch. There is none to run; the README says
   so, and #2 makes each harness carry one.
7. It did not say how to check the minimum Rust version. The section now gives the
   `rustup toolchain install` and `cargo +1.88` lines, and names the `dead_code` warning 1.88 prints.
8. Code, not text: the compile-time window checks in `src/lib.rs` warn under Kani with a lint rustc
   will turn into a hard error, and under Rust 1.88 with a `dead_code` false positive that fails a
   `-D warnings` build. Filed as
   [#4](https://github.com/partsfoundry/jh7110_clock_and_reset_devices/issues/4).

## Questions it would have asked a person

1. Is the `proofs` job meant to pass on a crate with no harness, and does the badge belong on the page
   before the first harness lands?
2. Which targets does the crate promise to build for? The README says `no_std` and names none.
3. Is the `dead_code` warning at the minimum Rust version a bug, given that the CI's minimum-version
   job passes?

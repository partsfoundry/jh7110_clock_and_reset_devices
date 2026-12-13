# The stranger cadence

The release's whole claim is that a stranger, given this repository and nothing else, can build
the crate and run its proofs from the README alone. A real agent runs that check on a
cadence, and the weekly `stranger cadence` job fails when the
last run is past 28 days.

What a run is:

1. Clone the repository fresh.
2. Follow the README and nothing else: build, test, and run the proofs.
   The README must name the build and test commands (with any feature a test target needs), the
   bare-metal build with `rustup target add`, the Kani install before the first `cargo kani`, how
   long the proofs take and how to run one harness, what a passing run prints that looks alarming,
   how to run and revert one falsification patch, and how to check the minimum Rust version.
   Each one it lacks is a finding.
3. Note every place the README lied, omitted, or assumed. Those are findings against the README,
   not against the stranger.
4. Record the date on the line below.

Last run: 2026-12-12

Result of that run: against `e9ea187`, the stranger built the crate, passed its tests, built it for
the three bare-metal targets and checked Rust 1.88, but guessed every command, because the README
named none. `cargo kani` found no harness to run: the crate has none yet, which
[issue 2](https://github.com/partsfoundry/jh7110_clock_and_reset_devices/issues/2) tracks. It found
seven gaps in the README, all fixed in the change that recorded the run, and one in the code, the
compile-time checks that warn under Kani and under Rust 1.88, filed as
[issue 4](https://github.com/partsfoundry/jh7110_clock_and_reset_devices/issues/4). The full record is
in [the run appendix](stranger-test-run-2026-12-12.md).

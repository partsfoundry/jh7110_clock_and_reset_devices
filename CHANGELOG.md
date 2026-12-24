# Changelog

Dates are UTC. One line per release, what changed and why, so a reader of the diff has the
sentence beside it.

## Unreleased

- First version.
- Rename the public const `SECOND_ETHERNET_PORT_BRING_UP` to `GMAC1_BRING_UP` and the ordinal test and Kani harness names to the devices they name, for crate-workflows v34's ordinals rule.
- `Device::set_rate`, `Device::read_clock` and `Device::read_reset` now refuse with one `Error`
  type in place of `RateRefusal` and `Option`. `Error` implements `Display` and
  `core::error::Error`, is `#[non_exhaustive]`, and gives each refusal its own variant; the two
  reads return `Result` with it.
- `Device::set_rate` now refuses a rate, and stores nothing, when `bus_root` selects phase-locked
  loop (PLL) 2 and the syscon's PLL2 words name no valid mode (`Error::PhaseLockedLoop2ModeInvalid`)
  or a feedback divider of zero (`Error::PhaseLockedLoop2FeedbackDividerZero`). Before, it worked
  the divider out from a default rate, so a faster PLL2 ran the card clock above the request.
- The trait `Windows` is now `Registers`, with the same three methods, and every register offset is
  a `u32`: in `read` and `write`, and in `USED_WINDOW_BYTES`. The trait documentation now states the
  contract an implementation and its caller keep: each access is one 32-bit access in call order,
  and the caller holds the windows alone for each `Device` call.

## 0.1.0-pre.1 - 2026-12-12

- First pre-release, cut so the release workflow is rehearsed end to end before 0.1.0; nothing is published to crates.io.

## BUGS

- The template's lag check guards the CI pin, not this file; a change that matters to a user of
  the crate belongs in a release line here.

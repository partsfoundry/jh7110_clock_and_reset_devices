# Changelog

Dates are UTC. One line per release, what changed and why, so a reader of the diff has the
sentence beside it.

## 0.1.0-pre.1 - 2026-12-24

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
- `DEVICES` is now a `&'static [Device]` slice, `Part`, `WindowName`, `Device` and `Counts` take
  `#[non_exhaustive]`, and `Device` and `Counts` keep their public fields. `Rate`'s fields are
  private, with one accessor for each value: `before`, `after`, `parent_hertz` and `hertz`.
- The trait `Windows` is now `Registers`, with the same three methods. Every register offset is a
  `u32`, in `read`, in `write` and in `USED_WINDOW_BYTES`. The trait documentation now states a
  contract. Each access is one 32-bit access in call order. The caller holds the windows alone for
  each `Device` call.
- `Device::bring_up` now returns `Result<Counts, BringUpError>`: `Ok(Counts)` when every clock
  in the plan runs, every reset releases and the walk refuses no step, and otherwise `BringUpError`
  carrying the `Counts`. The walk still runs to its end, so the counts are complete.
- `Counts::already_up` now also requires that each parent choice already read as selected. Before,
  a bring-up that changed a parent could report the device as already up.
- First pre-release, cut so the release workflow is rehearsed end to end before 0.1.0; nothing is published to crates.io.

## BUGS

- The template's lag check guards the CI pin, not this file; a change that matters to a user of
  the crate belongs in a release line here.

//! **One device's clocks and resets, named by the device's register base**: what a server holding
//! the shared windows needs to bring one device up for a client and to touch nothing else.
//!
//! A [`Device`] is one block of the chip, keyed by the physical address its own registers start at,
//! with the plan that brings it up in each domain it draws on. [`Device::at`] finds it by that
//! address, the device tree's `reg` base. Every store and read goes through [`Registers`], which
//! the caller implements, so this crate dereferences no pointer and a host test drives it against
//! an array.
//!
//! # BUGS
//!
//! - Each device's plan is this crate's constant, never the device tree's `clocks` and `resets`.
//!   A board whose tree wires a device differently gets the constant plan.
//! - The first gigabit Ethernet controller's transmit clock is fed from its reduced
//!   media-independent interface clock, the parent the v1.3B board's tree assigns, on every
//!   board. `jh7110_clock_and_reset::gmac0_transmit_parent` reads a
//!   tree's own assignment, and a server is not yet given its answer.

#![cfg_attr(not(test), no_std)]

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExample;

/// Each example fails to compile outside the crate, because its type is `#[non_exhaustive]`.
///
/// ```compile_fail,E0004
/// fn all(window: jh7110_clock_and_reset_devices::WindowName) {
///     use jh7110_clock_and_reset_devices::WindowName::*;
///     match window {
///         SystemTopGroup | System | AlwaysOn | SystemController => {}
///     }
/// }
/// ```
///
/// ```compile_fail,E0004
/// fn all(part: jh7110_clock_and_reset_devices::Part) {
///     use jh7110_clock_and_reset_devices::Part::*;
///     match part {
///         SystemTopGroup(_) | System(_) | AlwaysOn(_) | FirstEthernetPort(_) => {}
///     }
/// }
/// ```
///
/// ```compile_fail,E0639
/// let _ = jh7110_clock_and_reset_devices::Device {
///     base_physical_address: 0,
///     parts: &[],
///     rated_clock: None,
/// };
/// ```
///
/// ```compile_fail,E0639
/// let _ = jh7110_clock_and_reset_devices::Counts {
///     clocks_in_plan: 0,
///     clocks_running: 0,
///     resets_in_plan: 0,
///     resets_released: 0,
///     already_up: false,
///     refused: 0,
/// };
/// ```
///
/// ```compile_fail,E0639
/// let _ = jh7110_clock_and_reset_devices::BringUpError {
///     counts: jh7110_clock_and_reset_devices::Counts::default(),
/// };
/// ```
#[cfg(doctest)]
struct NonExhaustiveExamples;

use jh7110_clock_and_reset::{
    ALWAYS_ON, AlwaysOn, CLOCK_ENABLE, ClockId, ClockWord, Domain, ENTROPY_BRING_UP,
    GMAC0_BRING_UP, Gmac0BringUp, Gmac0Step, InterIntegratedCircuitClockWords,
    MAXIMUM_SD_CARD_DIVIDER, POWER_MANAGEMENT_CHIP_BUS_BRING_UP, Plan, RegisterAccess, ResetId,
    SD_IO_BRING_UP, SYSTEM, SYSTEM_CLOCK_ADVANCED_EXTENSIBLE_INTERFACE_CONFIGURATION_0,
    SYSTEM_CLOCK_ADVANCED_PERIPHERAL_BUS_FUNCTION, SYSTEM_CLOCK_BUS_ROOT,
    SYSTEM_CLOCK_SD_IO_SD_CARD,
    SYSTEM_CLOCK_SYSTEM_TOP_GROUP_ADVANCED_EXTENSIBLE_INTERFACE_ADVANCED_HIGH_PERFORMANCE_BUS,
    SYSTEM_TOP_GROUP, Step, System, SystemTopGroup, TransmitParent,
    advanced_extensible_interface_configuration_0_hertz, bring_up, is_deasserted,
    sd_card_divider_for,
};

/// **Which window a word lives in**: one of the three clock and reset domains a device draws on,
/// or the SYS syscon, whose PLL words a rate needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WindowName {
    /// The STG domain, [`SYSTEM_TOP_GROUP`].
    SystemTopGroup,
    /// The SYS domain, [`SYSTEM`].
    System,
    /// The always-on domain, [`ALWAYS_ON`].
    AlwaysOn,
    /// The SYS syscon, read for PLL2's rate and never written.
    SystemController,
}

/// **The bytes of each window a server touches**, counted from the window's base: every clock word
/// and every reset word of [`SYSTEM_TOP_GROUP`], [`SYSTEM`] and [`ALWAYS_ON`], and the syscon's
/// PLL2 words, lie in the window's first 4 KiB page, so a server needs one page of each.
pub const USED_WINDOW_BYTES: u32 = 0x1000;

/// The byte past a domain's last clock or reset word.
#[allow(
    dead_code,
    reason = "used by the compile-time checks below, which Rust 1.88 does not count as a use"
)]
const fn domain_end<D>(domain: &Domain<D>) -> u32 {
    let clocks = 4 * domain.clock_count();
    let reset_words = 4 * domain.reset_count().div_ceil(32);
    let assert_end = domain.reset_assert_offset() + reset_words;
    let status_end = domain.reset_status_offset() + reset_words;
    let resets = if assert_end > status_end {
        assert_end
    } else {
        status_end
    };
    if clocks > resets { clocks } else { resets }
}

// A block body, so the assertions are statements: Kani's own `assert!` ends in a semicolon, which
// rustc phases out in expression position.
const _: () = {
    assert!(domain_end(&SYSTEM_TOP_GROUP) <= USED_WINDOW_BYTES);
    assert!(domain_end(&SYSTEM) <= USED_WINDOW_BYTES);
    assert!(domain_end(&ALWAYS_ON) <= USED_WINDOW_BYTES);
};

/// The SYS syscon's PLL2 words, as `InterIntegratedCircuitClockWords` names them.
const PHASE_LOCKED_LOOP_2_WORDS: [u32; 3] = [0x2c, 0x30, 0x34];
const _: () = {
    assert!(PHASE_LOCKED_LOOP_2_WORDS[2] + 4 <= USED_WINDOW_BYTES);
};

/// The bit of the `bus_root` word that selects PLL2 over the oscillator.
const BUS_ROOT_SELECTS_PHASE_LOCKED_LOOP_2: u32 = 1 << 24;
/// `DACPD` (`PLLDACPD_MASK`, OpenBSD `stfclock.c`) in the syscon's word at `0x2c`: set in integer
/// mode and clear in fractional mode. OpenBSD, FreeBSD and Linux do not expand the name.
#[doc(alias = "PLLDACPD_MASK")]
const PHASE_LOCKED_LOOP_2_DACPD: u32 = 1 << 15;
/// `DSMPD` (`PLLDSMPD_MASK`, OpenBSD `stfclock.c`) in the syscon's word at `0x2c`: set in integer
/// mode and clear in fractional mode. OpenBSD, FreeBSD and Linux do not expand the name.
#[doc(alias = "PLLDSMPD_MASK")]
const PHASE_LOCKED_LOOP_2_DSMPD: u32 = 1 << 16;
/// `FBDIV` (`PLLFBDIV_MASK`, OpenBSD `stfclock.c`): the feedback divider in the syscon's word at
/// `0x2c`.
#[doc(alias = "PLLFBDIV_MASK")]
const PHASE_LOCKED_LOOP_2_FEEDBACK_DIVIDER_MASK: u32 = 0xfff << 17;

/// **32-bit access to the registers of the windows a server holds**, one word at a time. A host
/// test implements it over arrays; the server over its mapped pages.
///
/// # Contract
///
/// - Each [`read`](Self::read) and [`write`](Self::write) is one 32-bit access, made when the call
///   is made: never merged with another, split, repeated, dropped, or reordered against any other
///   access. A walk polls a status word until it changes, and it enables clocks before it releases
///   resets, which may be in another window.
/// - The caller holds the windows alone for the length of each [`Device`] call. A reset's assert
///   word carries other devices' lines, and a walk changes it by a read and a write, so another
///   writer between the two loses its change.
pub trait Registers {
    /// Whether the server holds `window`. A device drawing on a window it does not hold is a
    /// device it does not serve. [`WindowName`] is `#[non_exhaustive]`, so an implementation that
    /// matches it needs a wildcard arm, which answers `false` for a window it does not hold.
    fn is_held(&self, window: WindowName) -> bool;
    /// The word at byte `offset` of `window`, below [`USED_WINDOW_BYTES`] and 4-aligned.
    fn read(&mut self, window: WindowName, offset: u32) -> u32;
    /// Store `value` at byte `offset` of `window`, below [`USED_WINDOW_BYTES`] and 4-aligned. Never called for the syscon.
    fn write(&mut self, window: WindowName, offset: u32, value: u32);
}

/// **One share of a device's bring-up**: a plan and the domain it is of, or the first Ethernet
/// port's steps, which cross two domains. The domain is part of each plan's type, so a plan cannot
/// be put in another domain's variant; which window a variant means is this type's own table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Part {
    /// Steps run against the STG window, in the order the silicon needs.
    SystemTopGroup(Plan<'static, SystemTopGroup>),
    /// Steps run against the SYS window, in the order the silicon needs.
    System(Plan<'static, System>),
    /// Steps run against the always-on window, in the order the silicon needs.
    AlwaysOn(Plan<'static, AlwaysOn>),
    /// The first gigabit Ethernet controller's steps, against the SYS and always-on windows.
    FirstEthernetPort(Gmac0BringUp),
}

impl Part {
    /// The `index`th step of this part.
    fn step(&self, index: usize) -> Option<AnyStep> {
        match self {
            Part::SystemTopGroup(plan) => plan
                .steps()
                .get(index)
                .copied()
                .map(AnyStep::SystemTopGroup),
            Part::System(plan) => plan.steps().get(index).copied().map(AnyStep::System),
            Part::AlwaysOn(plan) => plan.steps().get(index).copied().map(AnyStep::AlwaysOn),
            Part::FirstEthernetPort(bring_up) => {
                // A plain loop: an iterator chain here unrolls far beyond what Kani can hold.
                for (at, step) in bring_up.steps().enumerate() {
                    if at == index {
                        return Some(match step {
                            Gmac0Step::System(step) => AnyStep::System(step),
                            Gmac0Step::AlwaysOn(step) => AnyStep::AlwaysOn(step),
                        });
                    }
                }
                None
            }
        }
    }
}

/// The steps of a device's parts in order, walked by two indices rather than by an iterator chain,
/// so that Kani unrolls a bounded loop instead of nested closures.
struct Steps<'a> {
    parts: &'a [Part],
    part: usize,
    step: usize,
}

impl Iterator for Steps<'_> {
    type Item = AnyStep;

    fn next(&mut self) -> Option<AnyStep> {
        while self.part < self.parts.len() {
            if let Some(step) = self.parts[self.part].step(self.step) {
                self.step += 1;
                return Some(step);
            }
            self.part += 1;
            self.step = 0;
        }
        None
    }
}

/// **One step and the domain it is of**, so steps of different domains can be walked as one list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AnyStep {
    SystemTopGroup(Step<SystemTopGroup>),
    System(Step<System>),
    AlwaysOn(Step<AlwaysOn>),
}

/// What a step does, with its domain spent: the identifier it names, as its domain numbers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    EnableClock(u32),
    SelectParent,
    DeassertReset(u32),
    /// A kind of step `Step` gains later, which this crate does not know the order of.
    Unknown,
}

fn kind<D>(step: &Step<D>) -> Kind {
    match *step {
        Step::EnableClock(clock) => Kind::EnableClock(clock.index()),
        Step::SelectParent { .. } => Kind::SelectParent,
        Step::DeassertReset(reset) => Kind::DeassertReset(reset.index()),
        _ => Kind::Unknown,
    }
}

impl AnyStep {
    fn window(&self) -> WindowName {
        match self {
            AnyStep::SystemTopGroup(_) => WindowName::SystemTopGroup,
            AnyStep::System(_) => WindowName::System,
            AnyStep::AlwaysOn(_) => WindowName::AlwaysOn,
        }
    }

    fn kind(&self) -> Kind {
        match self {
            AnyStep::SystemTopGroup(step) => kind(step),
            AnyStep::System(step) => kind(step),
            AnyStep::AlwaysOn(step) => kind(step),
        }
    }

    /// The byte offset of the clock word an `EnableClock` step names, or `None`.
    fn clock_offset(&self) -> Option<u32> {
        fn offset<D>(domain: &Domain<D>, step: &Step<D>) -> Option<u32> {
            match *step {
                Step::EnableClock(clock) => domain.clock_offset(clock),
                _ => None,
            }
        }
        match self {
            AnyStep::SystemTopGroup(step) => offset(&SYSTEM_TOP_GROUP, step),
            AnyStep::System(step) => offset(&SYSTEM, step),
            AnyStep::AlwaysOn(step) => offset(&ALWAYS_ON, step),
        }
    }

    /// The status word and mask of the reset a `DeassertReset` step names, or `None`.
    fn reset_status(&self) -> Option<(u32, u32)> {
        fn status<D>(domain: &Domain<D>, step: &Step<D>) -> Option<(u32, u32)> {
            match *step {
                Step::DeassertReset(reset) => domain
                    .reset_bit(reset)
                    .map(|bit| (bit.status_offset, bit.mask)),
                _ => None,
            }
        }
        match self {
            AnyStep::SystemTopGroup(step) => status(&SYSTEM_TOP_GROUP, step),
            AnyStep::System(step) => status(&SYSTEM, step),
            AnyStep::AlwaysOn(step) => status(&ALWAYS_ON, step),
        }
    }

    /// **Take this one step through `jh7110_clock_and_reset`'s own walk**, in its domain's window.
    fn take(
        self,
        registers: &mut impl Registers,
        maximum_status_reads: u32,
    ) -> Result<bool, jh7110_clock_and_reset::BringUpError> {
        let mut through = Through(registers);
        let taken = match self {
            AnyStep::SystemTopGroup(step) => bring_up(
                &SYSTEM_TOP_GROUP,
                Plan::new(core::slice::from_ref(&step)),
                &mut through,
                maximum_status_reads,
            ),
            AnyStep::System(step) => bring_up(
                &SYSTEM,
                Plan::new(core::slice::from_ref(&step)),
                &mut through,
                maximum_status_reads,
            ),
            AnyStep::AlwaysOn(step) => bring_up(
                &ALWAYS_ON,
                Plan::new(core::slice::from_ref(&step)),
                &mut through,
                maximum_status_reads,
            ),
        };
        taken.map(|done| done.was_already_up())
    }
}

/// **The caller's [`Registers`] as the register access `jh7110_clock_and_reset`'s walk takes**, one
/// implementation for each domain, so a step reaches only its own domain's window.
struct Through<'w, W: ?Sized>(&'w mut W);

impl<W: Registers + ?Sized> RegisterAccess<SystemTopGroup> for Through<'_, W> {
    fn read(&mut self, offset: u32) -> u32 {
        self.0.read(WindowName::SystemTopGroup, offset)
    }
    fn write(&mut self, offset: u32, value: u32) {
        self.0.write(WindowName::SystemTopGroup, offset, value);
    }
}

impl<W: Registers + ?Sized> RegisterAccess<System> for Through<'_, W> {
    fn read(&mut self, offset: u32) -> u32 {
        self.0.read(WindowName::System, offset)
    }
    fn write(&mut self, offset: u32, value: u32) {
        self.0.write(WindowName::System, offset, value);
    }
}

impl<W: Registers + ?Sized> RegisterAccess<AlwaysOn> for Through<'_, W> {
    fn read(&mut self, offset: u32) -> u32 {
        self.0.read(WindowName::AlwaysOn, offset)
    }
    fn write(&mut self, offset: u32, value: u32) {
        self.0.write(WindowName::AlwaysOn, offset, value);
    }
}

/// **A block of the chip that a server brings up**, keyed by the physical address its registers
/// start at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Device {
    /// The device tree's `reg` base for the block.
    pub base_physical_address: u64,
    /// What it needs, domain by domain.
    pub parts: &'static [Part],
    /// The one clock a client may set the rate of, a SYS clock, or `None`.
    pub rated_clock: Option<ClockId<System>>,
}

/// **What the gmac1 gigabit Ethernet controller needs**, wholly in the SYS domain. Identifiers
/// are mainline's `starfive,jh7110-crg.h` (`JH7110_SYSCLK_GMAC1_*`, `JH7110_SYSRST_GMAC1_*`), and
/// the order mirrors [`GMAC0_BRING_UP`]'s:
///
/// 1. The gigabit transmit gate (107) and the precision-time-protocol clock (102). The gigabit
///    transmit source (100) is a plain divider with no gate, so no step enables it.
/// 2. The transmit clock's parent, input 1 (`gmac1_rmii_rtx`, 101), while the clock is still
///    gated. The v1.3B board's tree assigns it for `gmac1` as for `gmac0`.
/// 3. The bus clocks (98 and 97) and the transmit clock (105). Its inverted twin (106) is an
///    inverter and has no gate.
/// 4. The two resets (66 and 67), released once every clock runs.
pub const GMAC1_BRING_UP: Plan<'static, System> = Plan::new(&[
    Step::EnableClock(ClockId::new(107)),
    Step::EnableClock(ClockId::new(102)),
    Step::SelectParent {
        clock: ClockId::new(105),
        parent: 1,
    },
    Step::EnableClock(ClockId::new(98)),
    Step::EnableClock(ClockId::new(97)),
    Step::EnableClock(ClockId::new(105)),
    Step::DeassertReset(ResetId::new(66)),
    Step::DeassertReset(ResetId::new(67)),
]);

/// **The pulse-width-modulation audio converter's bring-up**, SYS domain: its bus clock (clock 157,
/// `JH7110_SYSCLK_PWMDAC_APB`), its core clock (158, `JH7110_SYSCLK_PWMDAC_CORE`), then its reset
/// (reset 96, `JH7110_SYSRST_PWMDAC_APB`). The clocks and reset Linux's `jh7110.dtsi` gives the
/// `pwmdac` node, numbered as its binding headers number them.
pub const PULSE_WIDTH_MODULATION_AUDIO_BRING_UP: Plan<'static, System> = Plan::new(&[
    Step::EnableClock(ClockId::new(157)),
    Step::EnableClock(ClockId::new(158)),
    Step::DeassertReset(ResetId::new(96)),
]);

/// **The DMA engine's bring-up**, STG domain: its two bus clocks (clocks 27 and 28,
/// `JH7110_STGCLK_DMA1P_AXI` and `JH7110_STGCLK_DMA1P_AHB`), then its two resets (5 and 6,
/// `JH7110_STGRST_DMA1P_AXI` and `JH7110_STGRST_DMA1P_AHB`). The clocks and resets Linux's
/// `jh7110.dtsi` gives the `dma-controller@16050000` node, numbered as its binding headers number
/// them.
pub const AUDIO_DIRECT_MEMORY_ACCESS_BRING_UP: Plan<'static, SystemTopGroup> = Plan::new(&[
    Step::EnableClock(ClockId::new(27)),
    Step::EnableClock(ClockId::new(28)),
    Step::DeassertReset(ResetId::new(5)),
    Step::DeassertReset(ResetId::new(6)),
]);

/// **Every device a server serves.** The TRNG and both GMAC ports, both SD/MMC controllers, I2C5
/// (the bus to the PMIC), the pulse-width-modulation audio converter and the DMA engine that feeds
/// it. The bases are the published trees' `reg`, which both agree on.
pub const DEVICES: &[Device] = &[
    Device {
        base_physical_address: 0x1600_c000,
        parts: &[Part::SystemTopGroup(ENTROPY_BRING_UP)],
        rated_clock: None,
    },
    Device {
        base_physical_address: 0x1603_0000,
        parts: &[Part::FirstEthernetPort(
            GMAC0_BRING_UP
                .with_transmit_parent(TransmitParent::ReducedMediaIndependentInterfaceRtx),
        )],
        rated_clock: None,
    },
    Device {
        base_physical_address: 0x1604_0000,
        parts: &[Part::System(GMAC1_BRING_UP)],
        rated_clock: None,
    },
    Device {
        base_physical_address: 0x1601_0000,
        parts: &[Part::System(SD_IO_BRING_UP[0])],
        rated_clock: Some(SYSTEM_CLOCK_SD_IO_SD_CARD[0]),
    },
    Device {
        base_physical_address: 0x1602_0000,
        parts: &[Part::System(SD_IO_BRING_UP[1])],
        rated_clock: Some(SYSTEM_CLOCK_SD_IO_SD_CARD[1]),
    },
    Device {
        base_physical_address: 0x1205_0000,
        parts: &[Part::System(POWER_MANAGEMENT_CHIP_BUS_BRING_UP)],
        rated_clock: None,
    },
    Device {
        base_physical_address: 0x100b_0000,
        parts: &[Part::System(PULSE_WIDTH_MODULATION_AUDIO_BRING_UP)],
        rated_clock: None,
    },
    Device {
        base_physical_address: 0x1605_0000,
        parts: &[Part::SystemTopGroup(AUDIO_DIRECT_MEMORY_ACCESS_BRING_UP)],
        rated_clock: None,
    },
];

/// **What a device's bring-up did**, counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Counts {
    /// `EnableClock` steps in the plan.
    pub clocks_in_plan: u8,
    /// Of those, the clocks whose enable bit read back set.
    pub clocks_running: u8,
    /// `DeassertReset` steps in the plan.
    pub resets_in_plan: u8,
    /// Of those, the resets that read released within the poll bound.
    pub resets_released: u8,
    /// Every clock read enabled, every parent read as the plan's, and every reset read released
    /// before the walk wrote it.
    pub already_up: bool,
    /// Steps whose identifier the domain rejected, or whose kind the walk does not know, and so
    /// never stored.
    pub refused: u8,
}

impl Counts {
    /// Count one step the dependency's walk took, or refused: a step whose identifier its domain
    /// rejects, or whose parent is too wide, is refused before any store; a clock that did not read
    /// enabled or a reset that did not read released is in the plan and not up.
    fn count(
        &mut self,
        kind: Kind,
        taken: Result<bool, jh7110_clock_and_reset::BringUpError>,
        up_before: &mut bool,
    ) {
        let refused = matches!(
            taken
                .as_ref()
                .map_err(jh7110_clock_and_reset::BringUpError::error),
            Err(jh7110_clock_and_reset::Error::ClockOutsideDomain { .. }
                | jh7110_clock_and_reset::Error::ResetOutsideDomain { .. }
                | jh7110_clock_and_reset::Error::ParentTooWide { .. })
        );
        if refused {
            self.refused += 1;
            return;
        }
        *up_before &= taken == Ok(true);
        match kind {
            Kind::EnableClock(_) => {
                self.clocks_in_plan += 1;
                self.clocks_running += u8::from(taken.is_ok());
            }
            Kind::DeassertReset(_) => {
                self.resets_in_plan += 1;
                self.resets_released += u8::from(taken.is_ok());
            }
            Kind::SelectParent | Kind::Unknown => {}
        }
    }
}

/// **Why [`Device::bring_up`] did not bring the device up**: the [`Counts`] its walk recorded.
///
/// The walk ran to its end, so `counts` is complete: a clock did not read running, a reset did not
/// read released, or a step was refused.
///
/// Name: provisional. Considered `BringUpIncompleteError` and `IncompleteBringUpError`; the
/// dependency and `jh7110_pci_express` spell the walk's error `BringUpError`. It stays separate
/// from [`Error`] because the two entry points share no variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct BringUpError {
    /// What the walk did.
    ///
    /// Name: provisional. It holds [`Counts`], the crate's own name for the tallies.
    pub counts: Counts,
}

impl core::fmt::Display for BringUpError {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("the device did not come up")
    }
}

impl core::error::Error for BringUpError {}

/// **Why a device operation refused**: [`Device::set_rate`], [`Device::read_clock`] or
/// [`Device::read_reset`].
///
/// Name: provisional. Considered `RateRefusal`, which named only a rate and did not end `Error`,
/// and `RateError`, which left the reads outside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The device has no rated clock.
    NoRatedClock,
    /// The server does not hold the system window, [`WindowName::System`].
    ///
    /// Name: provisional. Considered `WindowNotHeld { window }`, which did not give the two
    /// window causes separate variants.
    SystemWindowNotHeld,
    /// The server does not hold the system controller window, [`WindowName::SystemController`].
    ///
    /// Name: provisional. Considered `SysconWindowNotHeld`; [`WindowName::SystemController`] is
    /// the window's own name in this crate.
    SystemControllerWindowNotHeld,
    /// A clock of the device's plan or its rate chain is past its domain's clocks.
    ///
    /// Name: provisional. Mirrors `jh7110_clock_and_reset::Error::ClockOutsideDomain`.
    #[non_exhaustive]
    ClockOutsideDomain {
        /// The clock's number in its domain.
        ///
        /// Name: provisional. Mirrors the dependency's field name.
        clock: u32,
    },
    /// `bus_root` selects PLL2 and `DACPD` and `DSMPD` differ in the syscon word `word`, which
    /// names neither integer nor fractional mode. Nothing is stored.
    ///
    /// Name: provisional. Considered `PhaseLockedLoop2RateUnknown`, one variant for both causes,
    /// which would not say which fault the word has.
    #[non_exhaustive]
    PhaseLockedLoop2ModeInvalid {
        /// The syscon's word at `0x2c`, as read.
        ///
        /// Name: provisional.
        word: u32,
    },
    /// `bus_root` selects PLL2 and `FBDIV` is zero in the syscon word `word`, whose `DACPD` and
    /// `DSMPD` agree. Nothing is stored.
    ///
    /// Name: provisional. Considered `PhaseLockedLoop2RateUnknown`, one variant for both causes,
    /// which would not say which fault the word has.
    #[non_exhaustive]
    PhaseLockedLoop2FeedbackDividerZero {
        /// The syscon's word at `0x2c`, as read.
        ///
        /// Name: provisional.
        word: u32,
    },
    /// Even the largest divider runs the clock faster than asked.
    NoRateAtOrBelow,
    /// The index is at or past the device's own clocks or resets.
    ///
    /// Name: provisional. Considered separate clock and reset variants and
    /// `IndexPastTheDevicesOwn`.
    #[non_exhaustive]
    IndexOutOfRange {
        /// The index asked for.
        ///
        /// Name: provisional. The argument's own name.
        index: u8,
    },
    /// A reset of the device's plan is past its domain's resets.
    ///
    /// Name: provisional. Mirrors `jh7110_clock_and_reset::Error::ResetOutsideDomain`.
    #[non_exhaustive]
    ResetOutsideDomain {
        /// The reset's number in its domain.
        ///
        /// Name: provisional. Mirrors the dependency's field name.
        reset: u32,
    },
}

impl core::fmt::Display for Error {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NoRatedClock => formatter.write_str("the device has no rated clock"),
            Self::SystemWindowNotHeld => {
                formatter.write_str("the server does not hold the system window")
            }
            Self::SystemControllerWindowNotHeld => {
                formatter.write_str("the server does not hold the system controller window")
            }
            Self::ClockOutsideDomain { clock } => {
                write!(formatter, "clock {clock} is past its domain's clocks")
            }
            Self::PhaseLockedLoop2ModeInvalid { word } => {
                write!(
                    formatter,
                    "the syscon word {word:#010x} names no valid PLL2 mode"
                )
            }
            Self::PhaseLockedLoop2FeedbackDividerZero { word } => {
                write!(
                    formatter,
                    "the syscon word {word:#010x} has a PLL2 feedback divider of zero"
                )
            }
            Self::NoRateAtOrBelow => {
                formatter.write_str("even the largest divider runs the clock faster than asked")
            }
            Self::IndexOutOfRange { index } => {
                write!(
                    formatter,
                    "index {index} is past the device's own clocks or resets"
                )
            }
            Self::ResetOutsideDomain { reset } => {
                write!(formatter, "reset {reset} is past its domain's resets")
            }
        }
    }
}

impl core::error::Error for Error {}

/// What [`Device::set_rate`] did: the clock's word before and after, and the rates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rate {
    // The clock's word before the store.
    before: u32,
    // The word read back after it.
    after: u32,
    // The parent's rate, from the silicon's own words.
    parent_hertz: u64,
    // The rate the clock now runs at.
    hertz: u64,
}

impl Rate {
    /// The clock's word before the store.
    #[must_use]
    pub const fn before(&self) -> u32 {
        self.before
    }

    /// The word read back after it.
    #[must_use]
    pub const fn after(&self) -> u32 {
        self.after
    }

    /// The parent's rate, from the silicon's own words.
    #[must_use]
    pub const fn parent_hertz(&self) -> u64 {
        self.parent_hertz
    }

    /// The rate the clock now runs at.
    #[must_use]
    pub const fn hertz(&self) -> u64 {
        self.hertz
    }
}

impl Device {
    /// **The device whose registers start at `base_physical_address`**, or `None`, which an address
    /// of 0 always is.
    #[must_use]
    pub fn at(base_physical_address: u64) -> Option<&'static Device> {
        DEVICES
            .iter()
            .find(|d| d.base_physical_address == base_physical_address)
    }

    /// Whether `registers` holds every window this device's plan draws on. [`Device::set_rate`]
    /// also needs the SYS window and the syscon, and checks for them itself.
    pub fn is_served_by(&self, registers: &impl Registers) -> bool {
        self.steps().all(|step| registers.is_held(step.window()))
    }

    /// The `index`th clock the plan enables, counted across the parts in order: its window and its
    /// domain's clock number.
    #[must_use]
    pub fn clock(&self, index: u8) -> Option<(WindowName, u32)> {
        let step = self.nth_step(index, |kind| matches!(kind, Kind::EnableClock(_)))?;
        match step.kind() {
            Kind::EnableClock(clock) => Some((step.window(), clock)),
            _ => None,
        }
    }

    /// The `index`th reset the plan releases, counted as [`Device::clock`] counts.
    #[must_use]
    pub fn reset(&self, index: u8) -> Option<(WindowName, u32)> {
        let step = self.nth_step(index, |kind| matches!(kind, Kind::DeassertReset(_)))?;
        match step.kind() {
            Kind::DeassertReset(reset) => Some((step.window(), reset)),
            _ => None,
        }
    }

    /// The `index`th step, counted across the parts in order, among those whose kind `wanted`
    /// accepts. Two plain loops, so Kani unrolls a bounded count instead of an iterator chain.
    fn nth_step(&self, index: u8, wanted: fn(Kind) -> bool) -> Option<AnyStep> {
        let mut seen = 0usize;
        let mut part = 0;
        while part < self.parts.len() {
            let mut at = 0;
            while let Some(step) = self.parts[part].step(at) {
                if wanted(step.kind()) {
                    if seen == usize::from(index) {
                        return Some(step);
                    }
                    seen += 1;
                }
                at += 1;
            }
            part += 1;
        }
        None
    }

    /// Every step of every part, in plan order.
    fn steps(&self) -> Steps<'_> {
        Steps {
            parts: self.parts,
            part: 0,
            step: 0,
        }
    }

    /// **Bring the device up**: every clock step of every part first (each parent choice where the
    /// plan puts it, before its clock's enable), then every reset, each polled at most
    /// `poll_limit.max(1)` times (a `poll_limit` of zero polls once). Each step goes through
    /// `jh7110_clock_and_reset`'s own walk, one step at a time; a step that fails is counted and the
    /// walk goes on to the next. Idempotent. The caller has checked [`Device::is_served_by`].
    ///
    /// Returns `Ok(counts)` when the finished walk left every clock in the plan running, every
    /// reset in the plan released and no step refused. The walk does not read a selected parent
    /// back, so `Ok` does not vouch for one.
    ///
    /// # Errors
    ///
    /// [`BringUpError`] when a clock did not read running, a reset did not read released, or a step
    /// was refused; the walk still takes every step, so the error carries the [`Counts`] of the
    /// whole walk.
    pub fn bring_up(
        &self,
        registers: &mut impl Registers,
        poll_limit: u32,
    ) -> Result<Counts, BringUpError> {
        let mut counts = Counts::default();
        let mut up_before = true;
        let maximum_status_reads = poll_limit.max(1);
        // Clocks before resets across the whole device, not part by part: a reset in one domain
        // may need a clock in another, and Linux's reset driver warns that a deassert against a
        // gated clock can hang.
        for step in self.steps() {
            match step.kind() {
                Kind::EnableClock(_) | Kind::SelectParent => {
                    let taken = step.take(registers, maximum_status_reads);
                    counts.count(step.kind(), taken, &mut up_before);
                }
                Kind::DeassertReset(_) => {}
                Kind::Unknown => counts.refused += 1,
            }
        }
        for step in self.steps() {
            if let Kind::DeassertReset(_) = step.kind() {
                let taken = step.take(registers, maximum_status_reads);
                counts.count(step.kind(), taken, &mut up_before);
            }
        }
        counts.already_up = up_before && counts.clocks_in_plan + counts.resets_in_plan > 0;
        if counts.refused == 0
            && counts.clocks_running == counts.clocks_in_plan
            && counts.resets_released == counts.resets_in_plan
        {
            Ok(counts)
        } else {
            Err(BringUpError { counts })
        }
    }

    /// **The `index`th clock's raw word**, read from the window that holds it.
    ///
    /// The caller has checked [`Device::is_served_by`].
    ///
    /// # Errors
    ///
    /// [`Error::IndexOutOfRange`] when `index` is at or past the device's own clocks, and
    /// [`Error::ClockOutsideDomain`] when the clock identifier its plan names is past its domain's
    /// clocks; neither reads the window.
    pub fn read_clock(&self, registers: &mut impl Registers, index: u8) -> Result<u32, Error> {
        let step = self
            .nth_step(index, |kind| matches!(kind, Kind::EnableClock(_)))
            .ok_or(Error::IndexOutOfRange { index })?;
        let Kind::EnableClock(clock) = step.kind() else {
            // `nth_step` answers only a step its predicate accepted.
            return Err(Error::IndexOutOfRange { index });
        };
        let offset = step
            .clock_offset()
            .ok_or(Error::ClockOutsideDomain { clock })?;
        Ok(registers.read(step.window(), offset))
    }

    /// **Whether the `index`th reset is released**, read from its own status bit alone. The other
    /// 31 lines of the status word belong to other devices, so nothing of them leaves this
    /// function.
    ///
    /// The caller has checked [`Device::is_served_by`].
    ///
    /// # Errors
    ///
    /// [`Error::IndexOutOfRange`] when `index` is at or past the device's own resets, and
    /// [`Error::ResetOutsideDomain`] when the reset identifier its plan names is past its domain's
    /// resets; neither reads the window.
    pub fn read_reset(&self, registers: &mut impl Registers, index: u8) -> Result<bool, Error> {
        let step = self
            .nth_step(index, |kind| matches!(kind, Kind::DeassertReset(_)))
            .ok_or(Error::IndexOutOfRange { index })?;
        let Kind::DeassertReset(reset) = step.kind() else {
            // `nth_step` answers only a step its predicate accepted.
            return Err(Error::IndexOutOfRange { index });
        };
        let (status_offset, mask) = step
            .reset_status()
            .ok_or(Error::ResetOutsideDomain { reset })?;
        Ok(is_deasserted(
            registers.read(step.window(), status_offset),
            mask,
        ))
    }

    /// **Run the rated clock at no more than `most_hertz`**: the smallest divider that does, the
    /// clock gated while the divider moves so the device never sees a half-switched clock, and its
    /// enable bit as found. The parent's rate comes from the SYS window's bus words and the
    /// syscon's PLL2 words.
    ///
    /// # Errors
    ///
    /// [`Error::NoRatedClock`], [`Error::SystemWindowNotHeld`],
    /// [`Error::SystemControllerWindowNotHeld`], [`Error::ClockOutsideDomain`],
    /// [`Error::PhaseLockedLoop2ModeInvalid`], [`Error::PhaseLockedLoop2FeedbackDividerZero`] and
    /// [`Error::NoRateAtOrBelow`], checked in that order. The two PLL2 refusals arise only when
    /// `bus_root` selects PLL2. A PLL2 pre-divider of zero is not refused: it is read as 1. No
    /// refusal stores anything.
    pub fn set_rate(&self, registers: &mut impl Registers, most_hertz: u64) -> Result<Rate, Error> {
        let clock = self.rated_clock.ok_or(Error::NoRatedClock)?;
        if !registers.is_held(WindowName::System) {
            return Err(Error::SystemWindowNotHeld);
        }
        if !registers.is_held(WindowName::SystemController) {
            return Err(Error::SystemControllerWindowNotHeld);
        }
        let offset = SYSTEM
            .clock_offset(clock)
            .ok_or(Error::ClockOutsideDomain {
                clock: clock.index(),
            })?;
        let mut system = |clock| {
            SYSTEM
                .clock_offset(clock)
                .map(|offset| registers.read(WindowName::System, offset))
                .ok_or(Error::ClockOutsideDomain {
                    clock: clock.index(),
                })
        };
        let bus_root = system(SYSTEM_CLOCK_BUS_ROOT)?;
        let configuration_0 = system(SYSTEM_CLOCK_ADVANCED_EXTENSIBLE_INTERFACE_CONFIGURATION_0)?;
        let top_group = system(
            SYSTEM_CLOCK_SYSTEM_TOP_GROUP_ADVANCED_EXTENSIBLE_INTERFACE_ADVANCED_HIGH_PERFORMANCE_BUS,
        )?;
        let peripheral = system(SYSTEM_CLOCK_ADVANCED_PERIPHERAL_BUS_FUNCTION)?;
        let [
            phase_locked_loop_0,
            phase_locked_loop_1,
            phase_locked_loop_2,
        ] = PHASE_LOCKED_LOOP_2_WORDS.map(|o| registers.read(WindowName::SystemController, o));
        // With either fault the dependency answers its default rate, a guess that a faster PLL2 breaks.
        if bus_root & BUS_ROOT_SELECTS_PHASE_LOCKED_LOOP_2 != 0 {
            let word = phase_locked_loop_0;
            if (word & PHASE_LOCKED_LOOP_2_DACPD == 0) != (word & PHASE_LOCKED_LOOP_2_DSMPD == 0) {
                return Err(Error::PhaseLockedLoop2ModeInvalid { word });
            }
            if word & PHASE_LOCKED_LOOP_2_FEEDBACK_DIVIDER_MASK == 0 {
                return Err(Error::PhaseLockedLoop2FeedbackDividerZero { word });
            }
        }
        let parent_hertz = advanced_extensible_interface_configuration_0_hertz(
            &InterIntegratedCircuitClockWords {
                bus_root,
                advanced_extensible_interface_configuration_0: configuration_0,
                system_top_group_advanced_extensible_interface_advanced_high_performance_bus:
                    top_group,
                advanced_peripheral_bus_function: peripheral,
                phase_locked_loop_2_dacpd_dsmpd_and_feedback_divider_word: phase_locked_loop_0,
                phase_locked_loop_2_post_divider_1_word: phase_locked_loop_1,
                phase_locked_loop_2_pre_divider_word: phase_locked_loop_2,
            },
        );
        if parent_hertz / u64::from(MAXIMUM_SD_CARD_DIVIDER) > most_hertz {
            return Err(Error::NoRateAtOrBelow);
        }
        let before = registers.read(WindowName::System, offset);
        // The divider is at most `MAXIMUM_SD_CARD_DIVIDER`, well inside the 24-bit field, so the
        // refusal is never taken; it maps to the nearest refusal rather than a panic.
        let gated = ClockWord::from_bits(before & !CLOCK_ENABLE)
            .with_divider(sd_card_divider_for(parent_hertz, most_hertz))
            .map_err(|_| Error::NoRateAtOrBelow)?
            .to_bits();
        registers.write(WindowName::System, offset, gated);
        registers.write(WindowName::System, offset, gated | (before & CLOCK_ENABLE));
        let after = registers.read(WindowName::System, offset);
        Ok(Rate {
            before,
            after,
            parent_hertz,
            hertz: parent_hertz / u64::from(ClockWord::from_bits(after).divider().max(1)),
        })
    }
}

#[cfg(test)]
mod tests;

// The Kani proofs, compiled only by `cargo kani`.
#[cfg(kani)]
mod verification;

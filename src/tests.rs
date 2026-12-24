//! The device table and its walk, driven against arrays that behave as the silicon does: a clock
//! word keeps what is stored, and a reset's status bit sets once its assert bit is clear.

use jh7110_clock_and_reset::{CLOCK_MULTIPLEXER_MASK, ResetId};

use super::*;

/// `gmac0_tx`, the always-on clock whose parent the Ethernet plan selects, and that parent,
/// `gmac0_rmii_rtx`: `jh7110_clock_and_reset`'s numbers, which it keeps to itself.
const ETHERNET_TRANSMIT_CLOCK: u32 = 5;
const ETHERNET_TRANSMIT_PARENT: u32 = 1;

/// What one store or read touched, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    Read(WindowName, u32),
    Write(WindowName, u32, u32),
}

/// Four windows of one page each, and every access in order.
struct Fake {
    words: [[u32; 1024]; 4],
    held: [bool; 4],
    /// Reset status bits that never set, by window, for a reset that stays held.
    stuck: [u32; 4],
    /// A window whose stores are dropped and which reads zero: a gated or absent block.
    dead: [bool; 4],
    log: Vec<Access>,
}

fn slot(w: WindowName) -> usize {
    match w {
        WindowName::SystemTopGroup => 0,
        WindowName::System => 1,
        WindowName::AlwaysOn => 2,
        WindowName::SystemController => 3,
    }
}

/// Any window's domain, for the fake to find words in without naming the domain's type.
struct Any;

fn domain(w: WindowName) -> Option<Domain<Any>> {
    fn any_domain<D>(d: &Domain<D>) -> Domain<Any> {
        Domain::new(
            d.reset_assert_offset(),
            d.reset_status_offset(),
            d.reset_count(),
            d.clock_count(),
        )
    }
    match w {
        WindowName::SystemTopGroup => Some(any_domain(&SYSTEM_TOP_GROUP)),
        WindowName::System => Some(any_domain(&SYSTEM)),
        WindowName::AlwaysOn => Some(any_domain(&ALWAYS_ON)),
        WindowName::SystemController => None,
    }
}

impl Fake {
    /// Every window held, every clock gated, every reset asserted.
    fn new() -> Fake {
        let mut f = Fake {
            words: [[0; 1024]; 4],
            held: [true; 4],
            stuck: [0; 4],
            dead: [false; 4],
            log: Vec::new(),
        };
        for w in [
            WindowName::SystemTopGroup,
            WindowName::System,
            WindowName::AlwaysOn,
        ] {
            let d = domain(w).unwrap();
            for id in (0..d.reset_count()).step_by(32) {
                f.words[slot(w)]
                    [(d.reset_bit(ResetId::new(id)).unwrap().assert_offset / 4) as usize] = !0;
            }
        }
        f
    }

    fn word(&self, w: WindowName, offset: u32) -> u32 {
        self.words[slot(w)][(offset / 4) as usize]
    }

    /// Every write, without the reads.
    fn writes(&self) -> Vec<(WindowName, u32, u32)> {
        self.log
            .iter()
            .filter_map(|a| match *a {
                Access::Write(w, o, v) => Some((w, o, v)),
                Access::Read(..) => None,
            })
            .collect()
    }
}

impl Registers for Fake {
    fn is_held(&self, window: WindowName) -> bool {
        self.held[slot(window)]
    }

    fn read(&mut self, window: WindowName, offset: u32) -> u32 {
        assert!(self.is_held(window), "read of a window not held");
        assert!(offset < USED_WINDOW_BYTES && offset.is_multiple_of(4));
        self.log.push(Access::Read(window, offset));
        if self.dead[slot(window)] {
            return 0;
        }
        // A status word reads as the complement of its assert word, less the stuck bits.
        if let Some(d) = domain(window) {
            let words = 4 * d.reset_count().div_ceil(32);
            if (d.reset_status_offset()..d.reset_status_offset() + words).contains(&offset) {
                let assert = self.word(
                    window,
                    offset - d.reset_status_offset() + d.reset_assert_offset(),
                );
                return !assert & !self.stuck[slot(window)];
            }
        }
        self.word(window, offset)
    }

    fn write(&mut self, window: WindowName, offset: u32, value: u32) {
        assert!(self.is_held(window), "write to a window not held");
        assert_ne!(
            window,
            WindowName::SystemController,
            "the syscon is never written"
        );
        assert!(offset < USED_WINDOW_BYTES && offset.is_multiple_of(4));
        self.log.push(Access::Write(window, offset, value));
        if !self.dead[slot(window)] {
            self.words[slot(window)][(offset / 4) as usize] = value;
        }
    }
}

fn ethernet() -> &'static Device {
    Device::at(0x1603_0000).unwrap()
}

fn entropy_source() -> &'static Device {
    Device::at(0x1600_c000).unwrap()
}

#[test]
fn every_badge_names_one_device_and_zero_names_none() {
    assert_eq!(Device::at(0), None);
    assert_eq!(Device::at(0x1603_0001), None);
    for (n, d) in DEVICES.iter().enumerate() {
        assert_ne!(d.base_physical_address, 0);
        assert!(
            DEVICES[..n]
                .iter()
                .all(|e| e.base_physical_address != d.base_physical_address)
        );
        assert_eq!(Device::at(d.base_physical_address), Some(d));
    }
}

#[test]
fn every_plan_names_only_identifiers_its_domain_has() {
    for d in DEVICES {
        let counts = d
            .bring_up(&mut Fake::new(), 1)
            .expect("every table device comes up");
        assert_eq!(counts.refused, 0, "{d:?}");
    }
}

#[test]
fn the_ethernet_port_comes_up_as_the_ruling_example_says() {
    let mut f = Fake::new();
    let counts = ethernet()
        .bring_up(&mut f, 4)
        .expect("the first Ethernet port comes up");
    assert_eq!(
        counts,
        Counts {
            clocks_in_plan: 6,
            clocks_running: 6,
            resets_in_plan: 2,
            resets_released: 2,
            already_up: false,
            refused: 0,
        }
    );
    // SYS 108, 111, 109, then the parent of AON 5, then AON 3, 2, 5, then AON resets 0 and 1.
    let clocks: Vec<_> = f.writes().into_iter().map(|(w, o, _)| (w, o)).collect();
    use WindowName::{AlwaysOn, System};
    let r0 = ALWAYS_ON.reset_bit(ResetId::new(0)).unwrap().assert_offset;
    assert_eq!(
        clocks,
        [
            (System, 108 * 4),
            (System, 111 * 4),
            (System, 109 * 4),
            (AlwaysOn, 5 * 4),
            (AlwaysOn, 3 * 4),
            (AlwaysOn, 2 * 4),
            (AlwaysOn, 5 * 4),
            (AlwaysOn, r0),
            (AlwaysOn, r0),
        ]
    );
    let transmit = f.word(AlwaysOn, ETHERNET_TRANSMIT_CLOCK * 4);
    assert_eq!(
        (transmit & CLOCK_MULTIPLEXER_MASK) >> 24,
        ETHERNET_TRANSMIT_PARENT
    );
    assert!(ClockWord::from_bits(transmit).is_enabled());
}

/// **The gmac1 port draws on the SYS window alone**, selects its transmit parent while the
/// transmit clock is gated, and releases exactly SYS resets 66 and 67 (bits 2 and 3 of the third
/// reset word): the words that are `gmac1`'s and no other device's.
#[test]
fn the_gmac1_ethernet_port_comes_up_in_the_system_window_alone() {
    let gmac1 = Device::at(0x1604_0000).unwrap();
    let mut f = Fake::new();
    let counts = gmac1.bring_up(&mut f, 4).expect("gmac1 comes up");
    assert_eq!(
        counts,
        Counts {
            clocks_in_plan: 5,
            clocks_running: 5,
            resets_in_plan: 2,
            resets_released: 2,
            already_up: false,
            refused: 0,
        }
    );
    use WindowName::System;
    let reset = SYSTEM.reset_bit(ResetId::new(66)).unwrap();
    assert_eq!(reset.mask, 1 << 2, "reset 66 is bit 2 of its word");
    let writes = f.writes();
    assert!(writes.iter().all(|&(w, _, _)| w == System));
    let offsets: Vec<u32> = writes.iter().map(|&(_, o, _)| o).collect();
    let r = reset.assert_offset;
    assert_eq!(
        offsets,
        [107 * 4, 102 * 4, 105 * 4, 98 * 4, 97 * 4, 105 * 4, r, r]
    );
    // The parent is input 1 (`gmac1_rmii_rtx`), chosen with the clock still gated.
    let transmit: Vec<u32> = writes
        .iter()
        .filter(|&&(_, o, _)| o == 105 * 4)
        .map(|&(_, _, v)| v)
        .collect();
    assert!(!ClockWord::from_bits(transmit[0]).is_enabled());
    assert_eq!((transmit[0] & CLOCK_MULTIPLEXER_MASK) >> 24, 1);
    assert!(ClockWord::from_bits(transmit[1]).is_enabled());
    // A reset line reads 1 while asserted; both of this port's are clear.
    assert_eq!(f.word(System, r) & 0b1100, 0);
}

#[test]
fn no_reset_is_released_before_every_clock_is_enabled() {
    for d in DEVICES {
        let mut f = Fake::new();
        d.bring_up(&mut f, 1).expect("every table device comes up");
        let writes = f.writes();
        let first_reset = writes.iter().position(|&(w, o, _)| {
            let r = domain(w).unwrap();
            o >= r.reset_assert_offset() && o < r.reset_assert_offset() + 16
        });
        let last_clock = writes
            .iter()
            .rposition(|&(w, o, _)| o < 4 * domain(w).unwrap().clock_count());
        if let (Some(reset), Some(clock)) = (first_reset, last_clock) {
            assert!(clock < reset, "{d:?}: a reset before a clock");
        }
    }
}

#[test]
fn a_parent_is_chosen_while_its_clock_is_still_gated() {
    let mut f = Fake::new();
    ethernet()
        .bring_up(&mut f, 1)
        .expect("the first Ethernet port comes up");
    let transmit = ETHERNET_TRANSMIT_CLOCK * 4;
    let stores: Vec<u32> = f
        .writes()
        .into_iter()
        .filter(|&(w, o, _)| w == WindowName::AlwaysOn && o == transmit)
        .map(|(_, _, v)| v)
        .collect();
    assert_eq!(stores.len(), 2);
    assert!(
        !ClockWord::from_bits(stores[0]).is_enabled(),
        "the parent store ran a live clock"
    );
    assert!(ClockWord::from_bits(stores[1]).is_enabled());
}

#[test]
fn a_reset_store_keeps_the_other_31_lines_of_its_word() {
    let mut f = Fake::new();
    entropy_source()
        .bring_up(&mut f, 1)
        .expect("the entropy source comes up");
    let bit = SYSTEM_TOP_GROUP.reset_bit(ResetId::new(3)).unwrap();
    assert_eq!(
        f.word(WindowName::SystemTopGroup, bit.assert_offset),
        !bit.mask
    );
}

#[test]
fn a_repeated_bring_up_says_already_up_and_changes_nothing() {
    let mut f = Fake::new();
    let first = entropy_source()
        .bring_up(&mut f, 1)
        .expect("the entropy source comes up");
    assert!(!first.already_up);
    let words = f.words;
    let repeated = entropy_source()
        .bring_up(&mut f, 1)
        .expect("the entropy source comes up");
    assert!(repeated.already_up);
    assert_eq!(f.words, words);
    assert_eq!(
        Counts {
            already_up: false,
            ..repeated
        },
        first
    );
}

#[test]
fn one_device_never_touches_another_devices_bits() {
    for d in DEVICES {
        let mut f = Fake::new();
        d.bring_up(&mut f, 1).expect("every table device comes up");
        let mine: Vec<(WindowName, u32)> = (0..).map_while(|i| d.clock(i)).collect();
        for (w, o, v) in f.writes() {
            let domain = domain(w).unwrap();
            if o < 4 * domain.clock_count() {
                assert!(mine.contains(&(w, o / 4)), "{d:?} wrote clock word {o:#x}");
            } else {
                // A reset word: only this device's own bits may change.
                let mask: u32 = (0..)
                    .map_while(|i| d.reset(i))
                    .filter(|&(rw, _)| rw == w)
                    .filter_map(|(_, r)| domain.reset_bit(ResetId::new(r)))
                    .filter(|b| b.assert_offset == o)
                    .map(|b| b.mask)
                    .fold(0, |a, m| a | m);
                assert_eq!(
                    !v & !mask,
                    0,
                    "{d:?} changed another device's reset at {o:#x}"
                );
            }
        }
    }
}

#[test]
fn a_dead_window_reads_as_clocks_not_running_and_resets_held() {
    let mut f = Fake::new();
    f.dead[slot(WindowName::SystemTopGroup)] = true;
    let counts = entropy_source()
        .bring_up(&mut f, 3)
        .expect_err("a dead window leaves the device down")
        .counts;
    assert_eq!((counts.clocks_in_plan, counts.clocks_running), (2, 0));
    assert_eq!((counts.resets_in_plan, counts.resets_released), (1, 0));
    // The poll bound held: three status reads for the one reset, after the one before the write.
    let bit = SYSTEM_TOP_GROUP.reset_bit(ResetId::new(3)).unwrap();
    let polls = f
        .log
        .iter()
        .filter(|a| **a == Access::Read(WindowName::SystemTopGroup, bit.status_offset))
        .count();
    assert_eq!(polls, 1 + 3);
}

#[test]
fn a_stuck_reset_is_counted_held() {
    let mut f = Fake::new();
    f.stuck[slot(WindowName::AlwaysOn)] = ALWAYS_ON.reset_bit(ResetId::new(1)).unwrap().mask;
    let counts = ethernet()
        .bring_up(&mut f, 2)
        .expect_err("a stuck reset leaves the device down")
        .counts;
    assert_eq!((counts.resets_in_plan, counts.resets_released), (2, 1));
    assert_eq!(counts.clocks_running, 6);
}

#[test]
fn the_audio_converter_and_its_engine_come_up_whole() {
    for (base, clocks, resets) in [(0x100b_0000, 2, 1), (0x1605_0000, 2, 2)] {
        let mut f = Fake::new();
        let counts = Device::at(base)
            .unwrap()
            .bring_up(&mut f, 4)
            .expect("the audio devices come up");
        assert_eq!(counts.clocks_in_plan, clocks);
        assert_eq!(counts.clocks_running, clocks);
        assert_eq!(counts.resets_in_plan, resets);
        assert_eq!(counts.resets_released, resets);
        assert_eq!(counts.refused, 0);
    }
}

#[test]
fn a_device_is_served_only_where_every_window_it_draws_on_is_held() {
    let mut f = Fake::new();
    f.held[slot(WindowName::AlwaysOn)] = false;
    assert!(!ethernet().is_served_by(&f));
    assert!(entropy_source().is_served_by(&f));
}

#[test]
fn a_read_reaches_the_devices_own_words_and_nothing_past_them() {
    let mut f = Fake::new();
    let d = ethernet();
    d.bring_up(&mut f, 1)
        .expect("the first Ethernet port comes up");
    assert_eq!(d.clock(0), Some((WindowName::System, 108)));
    assert_eq!(d.clock(5), Some((WindowName::AlwaysOn, 5)));
    assert_eq!(d.clock(6), None);
    assert!(ClockWord::from_bits(d.read_clock(&mut f, 5).unwrap()).is_enabled());
    assert_eq!(
        d.read_clock(&mut f, 9),
        Err(Error::IndexOutOfRange { index: 9 })
    );
    assert_eq!(d.reset(1), Some((WindowName::AlwaysOn, 1)));
    assert_eq!(d.read_reset(&mut f, 1), Ok(true));
    assert_eq!(
        d.read_reset(&mut f, 2),
        Err(Error::IndexOutOfRange { index: 2 })
    );
    // Hold line 0 again: line 1's answer, from the same status word, does not move.
    let zero = ALWAYS_ON.reset_bit(ResetId::new(0)).unwrap();
    f.words[slot(WindowName::AlwaysOn)][(zero.assert_offset / 4) as usize] |= zero.mask;
    assert_eq!(d.read_reset(&mut f, 0), Ok(false));
    assert_eq!(d.read_reset(&mut f, 1), Ok(true));
}

/// The SYS words radon's firmware leaves, as the storage bench read them: `bus_root` on PLL2,
/// `axi_cfg0` divided by 2 and PLL2 in integer mode at 1188 megahertz, so the card clock's parent runs at
/// 594 megahertz, with the card clock's own divider left at 2.
fn radon_like() -> Fake {
    let mut f = Fake::new();
    let system = slot(WindowName::System);
    f.words[system][SYSTEM_CLOCK_BUS_ROOT.index() as usize] = 1 << 24;
    f.words[system][SYSTEM_CLOCK_ADVANCED_EXTENSIBLE_INTERFACE_CONFIGURATION_0.index() as usize] =
        2;
    let system_controller = slot(WindowName::SystemController);
    // DACPD and DSMPD set, FBDIV 99; POSTDIV1 0 (divide by 1); PREDIV 2.
    f.words[system_controller][0x2c / 4] = 1 << 15 | 1 << 16 | 99 << 17;
    f.words[system_controller][0x34 / 4] = 2;
    f.words[system][SYSTEM_CLOCK_SD_IO_SD_CARD[1].index() as usize] = CLOCK_ENABLE | 2;
    f
}

#[test]
fn a_rate_is_the_fastest_at_or_below_the_ask_and_keeps_the_enable_bit() {
    let mut f = radon_like();
    let card = Device::at(0x1602_0000).unwrap();
    let rate = card.set_rate(&mut f, 50_000_000).unwrap();
    assert_eq!(rate.before(), CLOCK_ENABLE | 2);
    assert_eq!(rate.parent_hertz(), 594_000_000);
    assert_eq!(ClockWord::from_bits(rate.after()).divider(), 12);
    assert_eq!(rate.hertz(), 49_500_000);
    assert!(ClockWord::from_bits(rate.after()).is_enabled());
    // Gated while the divider moved.
    let stores: Vec<u32> = f.writes().into_iter().map(|(_, _, v)| v).collect();
    assert_eq!(stores.len(), 2);
    assert!(!ClockWord::from_bits(stores[0]).is_enabled());
}

#[test]
fn a_rate_is_refused_where_no_divider_reaches_it_or_no_rated_clock_exists() {
    let mut f = radon_like();
    let card = Device::at(0x1602_0000).unwrap();
    // 594 megahertz over 15 is 39.6 megahertz, so 1 megahertz cannot be reached.
    assert_eq!(
        card.set_rate(&mut f, 1_000_000),
        Err(Error::NoRateAtOrBelow)
    );
    assert_eq!(
        ethernet().set_rate(&mut f, 50_000_000),
        Err(Error::NoRatedClock)
    );
    assert!(f.writes().is_empty());
    f.held[slot(WindowName::SystemController)] = false;
    assert_eq!(
        card.set_rate(&mut f, 50_000_000),
        Err(Error::SystemControllerWindowNotHeld)
    );
}

#[test]
fn a_set_rate_refuses_each_window_and_a_clock_outside_its_domain() {
    let card = Device::at(0x1602_0000).unwrap();
    let mut f = radon_like();
    f.held[slot(WindowName::System)] = false;
    assert_eq!(
        card.set_rate(&mut f, 50_000_000),
        Err(Error::SystemWindowNotHeld)
    );
    assert!(f.writes().is_empty());
    let mut f = radon_like();
    f.held[slot(WindowName::SystemController)] = false;
    assert_eq!(
        card.set_rate(&mut f, 50_000_000),
        Err(Error::SystemControllerWindowNotHeld)
    );
    assert!(f.writes().is_empty());
    let mut f = radon_like();
    let outside = Device {
        base_physical_address: 0,
        parts: &[],
        rated_clock: Some(ClockId::new(9_999)),
    };
    assert_eq!(
        outside.set_rate(&mut f, 50_000_000),
        Err(Error::ClockOutsideDomain { clock: 9_999 })
    );
    assert!(f.writes().is_empty());
    assert_eq!(
        outside.set_rate(&mut f, 0),
        Err(Error::ClockOutsideDomain { clock: 9_999 })
    );
    assert!(f.writes().is_empty());
    f.held[slot(WindowName::SystemController)] = false;
    assert_eq!(
        outside.set_rate(&mut f, 50_000_000),
        Err(Error::SystemControllerWindowNotHeld)
    );
    assert!(f.writes().is_empty());
    // The documented order: no rated clock first, then the system window, then the syscon.
    let mut f = radon_like();
    f.held[slot(WindowName::System)] = false;
    f.held[slot(WindowName::SystemController)] = false;
    assert_eq!(
        ethernet().set_rate(&mut f, 50_000_000),
        Err(Error::NoRatedClock)
    );
    assert!(f.writes().is_empty());
    let mut f = radon_like();
    f.held[slot(WindowName::System)] = false;
    f.held[slot(WindowName::SystemController)] = false;
    assert_eq!(
        card.set_rate(&mut f, 50_000_000),
        Err(Error::SystemWindowNotHeld)
    );
    assert!(f.writes().is_empty());
}

#[test]
fn each_refusal_has_its_own_message() {
    assert_eq!(
        Error::NoRatedClock.to_string(),
        "the device has no rated clock"
    );
    assert_eq!(
        Error::SystemWindowNotHeld.to_string(),
        "the server does not hold the system window"
    );
    assert_eq!(
        Error::SystemControllerWindowNotHeld.to_string(),
        "the server does not hold the system controller window"
    );
    assert_eq!(
        Error::ClockOutsideDomain { clock: 7 }.to_string(),
        "clock 7 is past its domain's clocks"
    );
    assert_eq!(
        Error::NoRateAtOrBelow.to_string(),
        "even the largest divider runs the clock faster than asked"
    );
    assert_eq!(
        Error::PhaseLockedLoop2ModeInvalid { word: 0x8000 }.to_string(),
        "the syscon word 0x00008000 names no valid PLL2 mode"
    );
    assert_eq!(
        Error::PhaseLockedLoop2FeedbackDividerZero { word: 0x0001_8000 }.to_string(),
        "the syscon word 0x00018000 has a PLL2 feedback divider of zero"
    );
    assert_eq!(
        Error::IndexOutOfRange { index: 3 }.to_string(),
        "index 3 is past the device's own clocks or resets"
    );
    assert_eq!(
        Error::ResetOutsideDomain { reset: 5 }.to_string(),
        "reset 5 is past its domain's resets"
    );
    assert_eq!(
        BringUpError {
            counts: Counts::default(),
        }
        .to_string(),
        "the device did not come up"
    );
}

#[test]
fn each_domain_ends_where_its_words_end() {
    // The reset status words end each domain: SYS has 190 clocks and 4 reset words, STG 29 and 1,
    // the always-on domain 14 and 1.
    assert_eq!(domain_end(&SYSTEM_TOP_GROUP), 0x7c);
    assert_eq!(domain_end(&SYSTEM), 0x318);
    assert_eq!(domain_end(&ALWAYS_ON), 0x40);
    // Domains the chip does not have, where the clocks or the assert words end last instead.
    let clocks_last = Domain::<Any>::new(0x10, 0x14, 32, 100);
    assert_eq!(domain_end(&clocks_last), 0x190);
    let asserts_last = Domain::<Any>::new(0x100, 0x10, 32, 1);
    assert_eq!(domain_end(&asserts_last), 0x104);
}

/// The TRNG's one reset line, released before anything runs.
fn released_entropy_reset(f: &mut Fake) {
    let bit = SYSTEM_TOP_GROUP
        .reset_bit(ResetId::new(entropy_source().reset(0).unwrap().1))
        .unwrap();
    f.words[slot(WindowName::SystemTopGroup)][(bit.assert_offset / 4) as usize] &= !bit.mask;
}

#[test]
fn a_device_is_already_up_only_when_its_clocks_and_its_resets_both_were() {
    // Clocks gated, reset released.
    let mut f = Fake::new();
    released_entropy_reset(&mut f);
    assert!(
        !entropy_source()
            .bring_up(&mut f, 1)
            .expect("the entropy source comes up")
            .already_up
    );
    // Clocks running, reset held.
    let mut f = Fake::new();
    entropy_source()
        .bring_up(&mut f, 1)
        .expect("the entropy source comes up");
    let bit = SYSTEM_TOP_GROUP
        .reset_bit(ResetId::new(entropy_source().reset(0).unwrap().1))
        .unwrap();
    f.words[slot(WindowName::SystemTopGroup)][(bit.assert_offset / 4) as usize] |= bit.mask;
    assert!(
        !entropy_source()
            .bring_up(&mut f, 1)
            .expect("the entropy source comes up")
            .already_up
    );
}

/// The TRNG's first clock and its reset, as `jh7110_clock_and_reset` numbers them in the STG domain.
const ENTROPY_CLOCK: u32 = 15;
const ENTROPY_RESET: u32 = 3;

/// Parts the table does not hold: one clock, one reset, and steps past the domain's end.
const CLOCK_ALONE: &[Part] = &[Part::SystemTopGroup(Plan::new(&[Step::EnableClock(
    ClockId::new(ENTROPY_CLOCK),
)]))];
const RESET_ALONE: &[Part] = &[Part::SystemTopGroup(Plan::new(&[Step::DeassertReset(
    ResetId::new(ENTROPY_RESET),
)]))];
const REJECTED: &[Part] = &[Part::SystemTopGroup(Plan::new(&[
    Step::EnableClock(ClockId::new(9_999)),
    Step::SelectParent {
        clock: ClockId::new(9_999),
        parent: 1,
    },
    Step::DeassertReset(ResetId::new(9_999)),
]))];

#[test]
fn a_clock_that_does_not_run_leaves_the_device_down() {
    let clock_alone = Device {
        base_physical_address: 0,
        parts: CLOCK_ALONE,
        rated_clock: None,
    };
    let mut f = Fake::new();
    f.dead[slot(WindowName::SystemTopGroup)] = true;
    let counts = clock_alone
        .bring_up(&mut f, 1)
        .expect_err("a clock that does not run leaves the device down")
        .counts;
    assert_eq!((counts.clocks_in_plan, counts.clocks_running), (1, 0));
    assert_eq!((counts.resets_in_plan, counts.refused), (0, 0));
}

#[test]
fn a_plan_of_clocks_alone_or_resets_alone_can_be_already_up_and_an_empty_one_cannot() {
    let (clock_window, clock) = entropy_source().clock(0).unwrap();
    let (reset_window, reset) = entropy_source().reset(0).unwrap();
    let clocks_alone = Device {
        base_physical_address: 0,
        parts: CLOCK_ALONE,
        rated_clock: None,
    };
    let resets_alone = Device {
        base_physical_address: 0,
        parts: RESET_ALONE,
        rated_clock: None,
    };
    let nothing = Device {
        base_physical_address: 0,
        parts: &[],
        rated_clock: None,
    };
    assert_eq!(
        (clock_window, clock),
        (WindowName::SystemTopGroup, ENTROPY_CLOCK)
    );
    assert_eq!(
        (reset_window, reset),
        (WindowName::SystemTopGroup, ENTROPY_RESET)
    );
    let mut f = Fake::new();
    clocks_alone
        .bring_up(&mut f, 1)
        .expect("a clock alone comes up");
    assert!(
        clocks_alone
            .bring_up(&mut f, 1)
            .expect("a clock alone comes up")
            .already_up
    );
    released_entropy_reset(&mut f);
    assert!(
        resets_alone
            .bring_up(&mut f, 1)
            .expect("a reset alone comes up")
            .already_up
    );
    assert_eq!(nothing.bring_up(&mut f, 1), Ok(Counts::default()));
}

#[test]
fn a_step_its_domain_rejects_is_counted_refused_and_never_stored() {
    let bad = Device {
        base_physical_address: 0,
        parts: REJECTED,
        rated_clock: None,
    };
    let mut f = Fake::new();
    let counts = bad
        .bring_up(&mut f, 1)
        .expect_err("a rejected step leaves the device down")
        .counts;
    assert_eq!(counts.refused, 3);
    assert_eq!(counts.clocks_in_plan + counts.resets_in_plan, 0);
    assert!(f.writes().is_empty());
    // The step the domain rejects is still counted as the device's, and a read of it is refused by name.
    assert_eq!(bad.clock(0), Some((WindowName::SystemTopGroup, 9_999)));
    assert_eq!(
        bad.read_clock(&mut f, 0),
        Err(Error::ClockOutsideDomain { clock: 9_999 })
    );
    assert_eq!(
        bad.read_reset(&mut f, 0),
        Err(Error::ResetOutsideDomain { reset: 9_999 })
    );
    assert!(f.log.is_empty());
}

#[test]
fn a_parent_wider_than_the_multiplexer_field_is_counted_refused_and_never_stored() {
    const TOO_WIDE: &[Part] = &[Part::SystemTopGroup(Plan::new(&[Step::SelectParent {
        clock: ClockId::new(0),
        parent: 64,
    }]))];
    let bad = Device {
        base_physical_address: 0,
        parts: TOO_WIDE,
        rated_clock: None,
    };
    let mut f = Fake::new();
    let counts = bad
        .bring_up(&mut f, 1)
        .expect_err("a parent too wide leaves the device down")
        .counts;
    assert_eq!(counts.refused, 1);
    assert!(f.writes().is_empty());
}

#[test]
fn a_rate_exactly_the_slowest_divider_reaches_is_served() {
    let mut f = radon_like();
    let card = Device::at(0x1602_0000).unwrap();
    // 594 megahertz over 15.
    let rate = card.set_rate(&mut f, 39_600_000).unwrap();
    assert_eq!(rate.hertz(), 39_600_000);
    assert_eq!(ClockWord::from_bits(rate.after()).divider(), 15);
}

/// [`radon_like`] with `word` as the syscon's word at `0x2c`.
fn radon_like_with_phase_locked_loop_2(word: u32) -> Fake {
    let mut f = radon_like();
    f.words[slot(WindowName::SystemController)][0x2c / 4] = word;
    f
}

#[test]
fn a_rate_is_refused_where_the_phase_locked_loop_2_words_give_none() {
    const DACPD: u32 = 1 << 15;
    const DSMPD: u32 = 1 << 16;
    let card = Device::at(0x1602_0000).unwrap();
    let mode = |word| Error::PhaseLockedLoop2ModeInvalid { word };
    let divider = |word| Error::PhaseLockedLoop2FeedbackDividerZero { word };
    let cases = [
        (DACPD | 99 << 17, mode(DACPD | 99 << 17)),
        (DSMPD | 99 << 17, mode(DSMPD | 99 << 17)),
        // Both faults: the mode answers first.
        (DACPD, mode(DACPD)),
        (DACPD | DSMPD, divider(DACPD | DSMPD)),
        (0, divider(0)),
    ];
    for (word, refusal) in cases {
        let mut f = radon_like_with_phase_locked_loop_2(word);
        assert_eq!(card.set_rate(&mut f, 50_000_000), Err(refusal));
        assert!(f.writes().is_empty());
    }
    // Both refusals come before `NoRateAtOrBelow`.
    for (word, refusal) in [cases[0], cases[3]] {
        let mut f = radon_like_with_phase_locked_loop_2(word);
        assert_eq!(card.set_rate(&mut f, 0), Err(refusal));
        assert!(f.writes().is_empty());
    }
    // The edges of the divider field.
    for word in [DACPD | DSMPD | 1 << 17, DACPD | DSMPD | 0x800 << 17] {
        let mut f = radon_like_with_phase_locked_loop_2(word);
        assert!(!matches!(
            card.set_rate(&mut f, 50_000_000),
            Err(Error::PhaseLockedLoop2ModeInvalid { .. }
                | Error::PhaseLockedLoop2FeedbackDividerZero { .. })
        ));
    }
}

#[test]
fn a_rate_from_the_oscillator_ignores_the_phase_locked_loop_2_words() {
    let card = Device::at(0x1602_0000).unwrap();
    for word in [1 << 15, 0] {
        let mut f = radon_like_with_phase_locked_loop_2(word);
        f.words[slot(WindowName::System)][SYSTEM_CLOCK_BUS_ROOT.index() as usize] = 0;
        let rate = card.set_rate(&mut f, 50_000_000).unwrap();
        assert_eq!(rate.parent_hertz(), 12_000_000);
        assert_eq!(rate.hertz(), 12_000_000);
        assert_eq!(f.writes().len(), 2);
    }
}

#[test]
fn a_rate_is_served_from_phase_locked_loop_2_in_fractional_mode() {
    let card = Device::at(0x1602_0000).unwrap();
    let mut f = radon_like_with_phase_locked_loop_2(99 << 17);
    let rate = card.set_rate(&mut f, 50_000_000).unwrap();
    assert_eq!(rate.parent_hertz(), 594_000_000);
}

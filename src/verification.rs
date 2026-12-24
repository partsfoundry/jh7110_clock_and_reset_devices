//! **Machine-checked proofs (Kani) of the walk, the index lookups and the rate**, run with
//! `cargo kani`. The device table is this crate's own constant, so each harness covers every
//! device in it; the windows answer every read with any word the model checker chooses.

use super::*;
use jh7110_clock_and_reset::ResetBit;

/// The most words one device's plan names: its clock words and its reset words.
const MOST_WORDS: usize = 16;

/// The byte offset of clock `clock` in `window`, or `None` past the window's domain.
fn clock_word(window: WindowName, clock: u32) -> Option<u64> {
    let offset = match window {
        WindowName::SystemTopGroup => SYSTEM_TOP_GROUP.clock_offset(ClockId::new(clock)),
        WindowName::System => SYSTEM.clock_offset(ClockId::new(clock)),
        WindowName::AlwaysOn => ALWAYS_ON.clock_offset(ClockId::new(clock)),
        WindowName::SystemController => None,
    };
    offset.map(u64::from)
}

/// Reset `reset`'s line in `window`, or `None` past the window's domain.
fn reset_line(window: WindowName, reset: u32) -> Option<ResetBit> {
    match window {
        WindowName::SystemTopGroup => SYSTEM_TOP_GROUP.reset_bit(ResetId::new(reset)),
        WindowName::System => SYSTEM.reset_bit(ResetId::new(reset)),
        WindowName::AlwaysOn => ALWAYS_ON.reset_bit(ResetId::new(reset)),
        WindowName::SystemController => None,
    }
}

/// **The words `device` may store to**, as [`Device::clock`] and [`Device::reset`] name them: each
/// clock's word, and each reset's assert word with the mask of the device's own lines in it.
struct OwnWords {
    words: [(WindowName, u64, u32); MOST_WORDS],
    count: usize,
}

impl OwnWords {
    fn of(device: &Device) -> OwnWords {
        let mut own = OwnWords {
            words: [(WindowName::SystemController, 0, 0); MOST_WORDS],
            count: 0,
        };
        let mut index = 0;
        while let Some((window, clock)) = device.clock(index) {
            if let Some(offset) = clock_word(window, clock) {
                own.add(window, offset, 0);
            }
            index += 1;
        }
        let mut index = 0;
        while let Some((window, reset)) = device.reset(index) {
            if let Some(bit) = reset_line(window, reset) {
                own.add(window, u64::from(bit.assert_offset), bit.mask);
            }
            index += 1;
        }
        own
    }

    fn add(&mut self, window: WindowName, offset: u64, mask: u32) {
        let mut i = 0;
        while i < self.count {
            let (w, o, m) = self.words[i];
            if w == window && o == offset {
                self.words[i] = (w, o, m | mask);
                return;
            }
            i += 1;
        }
        self.words[self.count] = (window, offset, mask);
        self.count += 1;
    }

    /// The mask of the device's reset lines in the word, or `None` when the word is not the
    /// device's at all. A clock word answers `Some(0)`.
    fn mask(&self, window: WindowName, offset: u64) -> Option<u32> {
        let mut i = 0;
        while i < self.count {
            let (w, o, m) = self.words[i];
            if w == window && o == offset {
                return Some(m);
            }
            i += 1;
        }
        None
    }

    /// Whether `offset` of `window` is one of the device's reset assert words.
    fn is_reset_word(&self, window: WindowName, offset: u64) -> bool {
        let mut i = 0;
        while i < self.count {
            let (w, o, m) = self.words[i];
            if w == window && o == offset && m != 0 {
                return true;
            }
            i += 1;
        }
        false
    }
}

/// **Windows that answer every read with any word**, hold any window, and check each store
/// against one device's own words: the word is the device's, and a store to a reset word changes
/// no bit of it but the device's own lines, against the read just before it.
struct CheckedWindows {
    own: OwnWords,
    last_read: Option<(WindowName, u64, u32)>,
    stores: u32,
}

impl Windows for CheckedWindows {
    fn is_held(&self, _window: WindowName) -> bool {
        kani::any()
    }

    fn read(&mut self, window: WindowName, offset: u64) -> u32 {
        let value = kani::any();
        self.last_read = Some((window, offset, value));
        value
    }

    fn write(&mut self, window: WindowName, offset: u64, value: u32) {
        self.stores += 1;
        let mask = self.own.mask(window, offset);
        assert!(mask.is_some(), "a store outside the device's own words");
        if self.own.is_reset_word(window, offset) {
            let Some((read_window, read_offset, read)) = self.last_read else {
                panic!("a reset word stored with no read before it");
            };
            assert!(read_window == window && read_offset == offset);
            assert_eq!(
                (value ^ read) & !mask.unwrap_or(0),
                0,
                "a store changed another device's reset line"
            );
        }
    }
}

/// Falsification: replayable `falsifications/verification.a_walk_stores_only_to_the_devices_own_words.patch`
///
/// **For every device in the table and every word its windows answer, [`Device::bring_up`] stores
/// only to the words [`Device::clock`] and [`Device::reset`] name for that device**, and a store
/// to a reset word changes no other device's line in it. The poll bound runs to 2, every bound
/// above which repeats the same status read.
#[kani::proof]
#[kani::unwind(17)]
fn a_walk_stores_only_to_the_devices_own_words() {
    // Each device in turn, so the model checker sees one table entry at a time.
    for device in &DEVICES {
        let mut windows = CheckedWindows {
            own: OwnWords::of(device),
            last_read: None,
            stores: 0,
        };
        let poll_limit: u32 = kani::any();
        kani::assume(poll_limit <= 2);
        device.bring_up(&mut windows, poll_limit);
        assert!(windows.stores > 0);
    }
}

/// How many clocks and how many resets `part` names, counted from its steps alone.
fn part_counts(part: &Part) -> (usize, usize) {
    fn count<D>(steps: &[Step<D>]) -> (usize, usize) {
        let (mut clocks, mut resets) = (0, 0);
        for step in steps {
            match step {
                Step::EnableClock(_) => clocks += 1,
                Step::DeassertReset(_) => resets += 1,
                _ => {}
            }
        }
        (clocks, resets)
    }
    match part {
        Part::SystemTopGroup(plan) => count(plan.steps()),
        Part::System(plan) => count(plan.steps()),
        Part::AlwaysOn(plan) => count(plan.steps()),
        Part::FirstEthernetPort(bring_up) => {
            let (mut clocks, mut resets) = (0, 0);
            for step in bring_up.steps() {
                let (c, r) = match step {
                    Gmac0Step::System(step) => count(&[step]),
                    Gmac0Step::AlwaysOn(step) => count(&[step]),
                };
                clocks += c;
                resets += r;
            }
            (clocks, resets)
        }
    }
}

/// How many clocks and resets `device`'s parts have, counted from their own steps.
fn own_counts(device: &Device) -> (usize, usize) {
    let (mut clocks, mut resets) = (0, 0);
    for part in device.parts {
        let (c, r) = part_counts(part);
        clocks += c;
        resets += r;
    }
    (clocks, resets)
}

/// Windows for one lookup on `device`: its own words, no read yet, no store.
fn windows_for(device: &Device) -> CheckedWindows {
    CheckedWindows {
        own: OwnWords::of(device),
        last_read: None,
        stores: 0,
    }
}

/// `Device::clock` answers `Some` exactly below the device's own clock count, for any index.
fn check_clock(device: &Device) {
    let index: u8 = kani::any();
    let (clocks, _) = own_counts(device);
    assert_eq!(device.clock(index).is_some(), usize::from(index) < clocks);
}

/// `Device::reset` answers `Some` exactly below the device's own reset count, for any index.
fn check_reset(device: &Device) {
    let index: u8 = kani::any();
    let (_, resets) = own_counts(device);
    assert_eq!(device.reset(index).is_some(), usize::from(index) < resets);
}

/// `Device::read_clock` answers `Ok` exactly below the clock count, refuses the index with
/// [`Error::IndexOutOfRange`] at or past it, and stores nothing.
fn check_read_clock(device: &Device) {
    let index: u8 = kani::any();
    let (clocks, _) = own_counts(device);
    let mut windows = windows_for(device);
    let result = device.read_clock(&mut windows, index);
    if usize::from(index) < clocks {
        assert!(result.is_ok());
    } else {
        assert_eq!(result, Err(Error::IndexOutOfRange { index }));
    }
    assert_eq!(windows.stores, 0);
}

/// `Device::read_reset` answers `Ok` exactly below the reset count, refuses the index with
/// [`Error::IndexOutOfRange`] at or past it, and stores nothing.
fn check_read_reset(device: &Device) {
    let index: u8 = kani::any();
    let (_, resets) = own_counts(device);
    let mut windows = windows_for(device);
    let result = device.read_reset(&mut windows, index);
    if usize::from(index) < resets {
        assert!(result.is_ok());
    } else {
        assert_eq!(result, Err(Error::IndexOutOfRange { index }));
    }
    assert_eq!(windows.stores, 0);
}

/// Falsification: replayable `falsifications/verification.clock_past_the_devices_own_answers_none_for_the_entropy_source.patch`
///
/// `Device::clock` on `DEVICES[0]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn clock_past_the_devices_own_answers_none_for_the_entropy_source() {
    check_clock(&DEVICES[0]);
}

/// Falsification: replayable `falsifications/verification.clock_past_the_devices_own_answers_none_for_the_first_ethernet_port.patch`
///
/// `Device::clock` on `DEVICES[1]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn clock_past_the_devices_own_answers_none_for_the_first_ethernet_port() {
    check_clock(&DEVICES[1]);
}

/// Falsification: replayable `falsifications/verification.clock_past_the_devices_own_answers_none_for_the_gmac1_ethernet_port.patch`
///
/// `Device::clock` on `DEVICES[2]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn clock_past_the_devices_own_answers_none_for_the_gmac1_ethernet_port() {
    check_clock(&DEVICES[2]);
}

/// Falsification: replayable `falsifications/verification.clock_past_the_devices_own_answers_none_for_the_first_sd_card_controller.patch`
///
/// `Device::clock` on `DEVICES[3]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn clock_past_the_devices_own_answers_none_for_the_first_sd_card_controller() {
    check_clock(&DEVICES[3]);
}

/// Falsification: replayable `falsifications/verification.clock_past_the_devices_own_answers_none_for_the_sd_io_1_sd_card_controller.patch`
///
/// `Device::clock` on `DEVICES[4]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn clock_past_the_devices_own_answers_none_for_the_sd_io_1_sd_card_controller() {
    check_clock(&DEVICES[4]);
}

/// Falsification: replayable `falsifications/verification.clock_past_the_devices_own_answers_none_for_the_power_management_chip_bus.patch`
///
/// `Device::clock` on `DEVICES[5]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn clock_past_the_devices_own_answers_none_for_the_power_management_chip_bus() {
    check_clock(&DEVICES[5]);
}

/// Falsification: replayable `falsifications/verification.clock_past_the_devices_own_answers_none_for_the_pulse_width_modulation_audio.patch`
///
/// `Device::clock` on `DEVICES[6]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn clock_past_the_devices_own_answers_none_for_the_pulse_width_modulation_audio() {
    check_clock(&DEVICES[6]);
}

/// Falsification: replayable `falsifications/verification.clock_past_the_devices_own_answers_none_for_the_audio_direct_memory_access.patch`
///
/// `Device::clock` on `DEVICES[7]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn clock_past_the_devices_own_answers_none_for_the_audio_direct_memory_access() {
    check_clock(&DEVICES[7]);
}

/// Falsification: replayable `falsifications/verification.reset_past_the_devices_own_answers_none_for_the_entropy_source.patch`
///
/// `Device::reset` on `DEVICES[0]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn reset_past_the_devices_own_answers_none_for_the_entropy_source() {
    check_reset(&DEVICES[0]);
}

/// Falsification: replayable `falsifications/verification.reset_past_the_devices_own_answers_none_for_the_first_ethernet_port.patch`
///
/// `Device::reset` on `DEVICES[1]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn reset_past_the_devices_own_answers_none_for_the_first_ethernet_port() {
    check_reset(&DEVICES[1]);
}

/// Falsification: replayable `falsifications/verification.reset_past_the_devices_own_answers_none_for_the_gmac1_ethernet_port.patch`
///
/// `Device::reset` on `DEVICES[2]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn reset_past_the_devices_own_answers_none_for_the_gmac1_ethernet_port() {
    check_reset(&DEVICES[2]);
}

/// Falsification: replayable `falsifications/verification.reset_past_the_devices_own_answers_none_for_the_first_sd_card_controller.patch`
///
/// `Device::reset` on `DEVICES[3]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn reset_past_the_devices_own_answers_none_for_the_first_sd_card_controller() {
    check_reset(&DEVICES[3]);
}

/// Falsification: replayable `falsifications/verification.reset_past_the_devices_own_answers_none_for_the_sd_io_1_sd_card_controller.patch`
///
/// `Device::reset` on `DEVICES[4]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn reset_past_the_devices_own_answers_none_for_the_sd_io_1_sd_card_controller() {
    check_reset(&DEVICES[4]);
}

/// Falsification: replayable `falsifications/verification.reset_past_the_devices_own_answers_none_for_the_power_management_chip_bus.patch`
///
/// `Device::reset` on `DEVICES[5]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn reset_past_the_devices_own_answers_none_for_the_power_management_chip_bus() {
    check_reset(&DEVICES[5]);
}

/// Falsification: replayable `falsifications/verification.reset_past_the_devices_own_answers_none_for_the_pulse_width_modulation_audio.patch`
///
/// `Device::reset` on `DEVICES[6]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn reset_past_the_devices_own_answers_none_for_the_pulse_width_modulation_audio() {
    check_reset(&DEVICES[6]);
}

/// Falsification: replayable `falsifications/verification.reset_past_the_devices_own_answers_none_for_the_audio_direct_memory_access.patch`
///
/// `Device::reset` on `DEVICES[7]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn reset_past_the_devices_own_answers_none_for_the_audio_direct_memory_access() {
    check_reset(&DEVICES[7]);
}

/// Falsification: replayable `falsifications/verification.read_clock_past_the_devices_own_is_refused_for_the_entropy_source.patch`
///
/// `Device::read_clock` on `DEVICES[0]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn read_clock_past_the_devices_own_is_refused_for_the_entropy_source() {
    check_read_clock(&DEVICES[0]);
}

/// Falsification: replayable `falsifications/verification.read_clock_past_the_devices_own_is_refused_for_the_first_ethernet_port.patch`
///
/// `Device::read_clock` on `DEVICES[1]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn read_clock_past_the_devices_own_is_refused_for_the_first_ethernet_port() {
    check_read_clock(&DEVICES[1]);
}

/// Falsification: replayable `falsifications/verification.read_clock_past_the_devices_own_is_refused_for_the_gmac1_ethernet_port.patch`
///
/// `Device::read_clock` on `DEVICES[2]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn read_clock_past_the_devices_own_is_refused_for_the_gmac1_ethernet_port() {
    check_read_clock(&DEVICES[2]);
}

/// Falsification: replayable `falsifications/verification.read_clock_past_the_devices_own_is_refused_for_the_first_sd_card_controller.patch`
///
/// `Device::read_clock` on `DEVICES[3]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn read_clock_past_the_devices_own_is_refused_for_the_first_sd_card_controller() {
    check_read_clock(&DEVICES[3]);
}

/// Falsification: replayable `falsifications/verification.read_clock_past_the_devices_own_is_refused_for_the_sd_io_1_sd_card_controller.patch`
///
/// `Device::read_clock` on `DEVICES[4]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn read_clock_past_the_devices_own_is_refused_for_the_sd_io_1_sd_card_controller() {
    check_read_clock(&DEVICES[4]);
}

/// Falsification: replayable `falsifications/verification.read_clock_past_the_devices_own_is_refused_for_the_power_management_chip_bus.patch`
///
/// `Device::read_clock` on `DEVICES[5]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn read_clock_past_the_devices_own_is_refused_for_the_power_management_chip_bus() {
    check_read_clock(&DEVICES[5]);
}

/// Falsification: replayable `falsifications/verification.read_clock_past_the_devices_own_is_refused_for_the_pulse_width_modulation_audio.patch`
///
/// `Device::read_clock` on `DEVICES[6]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn read_clock_past_the_devices_own_is_refused_for_the_pulse_width_modulation_audio() {
    check_read_clock(&DEVICES[6]);
}

/// Falsification: replayable `falsifications/verification.read_clock_past_the_devices_own_is_refused_for_the_audio_direct_memory_access.patch`
///
/// `Device::read_clock` on `DEVICES[7]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn read_clock_past_the_devices_own_is_refused_for_the_audio_direct_memory_access() {
    check_read_clock(&DEVICES[7]);
}

/// Falsification: replayable `falsifications/verification.read_reset_past_the_devices_own_is_refused_for_the_entropy_source.patch`
///
/// `Device::read_reset` on `DEVICES[0]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn read_reset_past_the_devices_own_is_refused_for_the_entropy_source() {
    check_read_reset(&DEVICES[0]);
}

/// Falsification: replayable `falsifications/verification.read_reset_past_the_devices_own_is_refused_for_the_first_ethernet_port.patch`
///
/// `Device::read_reset` on `DEVICES[1]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn read_reset_past_the_devices_own_is_refused_for_the_first_ethernet_port() {
    check_read_reset(&DEVICES[1]);
}

/// Falsification: replayable `falsifications/verification.read_reset_past_the_devices_own_is_refused_for_the_gmac1_ethernet_port.patch`
///
/// `Device::read_reset` on `DEVICES[2]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn read_reset_past_the_devices_own_is_refused_for_the_gmac1_ethernet_port() {
    check_read_reset(&DEVICES[2]);
}

/// Falsification: replayable `falsifications/verification.read_reset_past_the_devices_own_is_refused_for_the_first_sd_card_controller.patch`
///
/// `Device::read_reset` on `DEVICES[3]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn read_reset_past_the_devices_own_is_refused_for_the_first_sd_card_controller() {
    check_read_reset(&DEVICES[3]);
}

/// Falsification: replayable `falsifications/verification.read_reset_past_the_devices_own_is_refused_for_the_sd_io_1_sd_card_controller.patch`
///
/// `Device::read_reset` on `DEVICES[4]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn read_reset_past_the_devices_own_is_refused_for_the_sd_io_1_sd_card_controller() {
    check_read_reset(&DEVICES[4]);
}

/// Falsification: replayable `falsifications/verification.read_reset_past_the_devices_own_is_refused_for_the_power_management_chip_bus.patch`
///
/// `Device::read_reset` on `DEVICES[5]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn read_reset_past_the_devices_own_is_refused_for_the_power_management_chip_bus() {
    check_read_reset(&DEVICES[5]);
}

/// Falsification: replayable `falsifications/verification.read_reset_past_the_devices_own_is_refused_for_the_pulse_width_modulation_audio.patch`
///
/// `Device::read_reset` on `DEVICES[6]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn read_reset_past_the_devices_own_is_refused_for_the_pulse_width_modulation_audio() {
    check_read_reset(&DEVICES[6]);
}

/// Falsification: replayable `falsifications/verification.read_reset_past_the_devices_own_is_refused_for_the_audio_direct_memory_access.patch`
///
/// `Device::read_reset` on `DEVICES[7]` for any index; the 32 index harnesses (four lookups, eight
/// devices) together cover every device and every lookup, one at a time so each proof stays small.
#[kani::proof]
#[kani::unwind(17)]
fn read_reset_past_the_devices_own_is_refused_for_the_audio_direct_memory_access() {
    check_read_reset(&DEVICES[7]);
}

/// The most distinct words one [`Device::set_rate`] call touches: four SYS bus words, three
/// syscon words and the card clock's own word.
const MOST_RATE_WORDS: usize = 8;

/// **Windows that keep what is stored**, every word starting as any value, and count the stores:
/// a word read twice answers the same, and a word read after a store answers the store.
struct RememberingWindows {
    words: [(WindowName, u64, u32); MOST_RATE_WORDS],
    count: usize,
    held: [bool; 4],
    stores: u32,
    first_store: Option<u32>,
}

impl RememberingWindows {
    fn new() -> RememberingWindows {
        RememberingWindows {
            words: [(WindowName::SystemController, 0, 0); MOST_RATE_WORDS],
            count: 0,
            held: kani::any(),
            stores: 0,
            first_store: None,
        }
    }

    fn find(&self, window: WindowName, offset: u64) -> Option<usize> {
        let mut i = 0;
        while i < self.count {
            if self.words[i].0 == window && self.words[i].1 == offset {
                return Some(i);
            }
            i += 1;
        }
        None
    }
}

fn held_index(window: WindowName) -> usize {
    match window {
        WindowName::SystemTopGroup => 0,
        WindowName::System => 1,
        WindowName::AlwaysOn => 2,
        WindowName::SystemController => 3,
    }
}

impl Windows for RememberingWindows {
    fn is_held(&self, window: WindowName) -> bool {
        self.held[held_index(window)]
    }

    fn read(&mut self, window: WindowName, offset: u64) -> u32 {
        assert!(self.is_held(window), "a read of a window not held");
        if let Some(i) = self.find(window, offset) {
            return self.words[i].2;
        }
        let value = kani::any();
        self.words[self.count] = (window, offset, value);
        self.count += 1;
        value
    }

    fn write(&mut self, window: WindowName, offset: u64, value: u32) {
        assert!(self.is_held(window), "a store to a window not held");
        assert!(window == WindowName::System, "a rate stored outside SYS");
        self.stores += 1;
        if self.first_store.is_none() {
            self.first_store = Some(value);
        }
        let i = self.find(window, offset).unwrap_or(self.count);
        if i == self.count {
            self.count += 1;
        }
        self.words[i] = (window, offset, value);
    }
}

/// Falsification: replayable `falsifications/verification.a_rate_is_at_or_below_the_request_or_refused_with_no_store.patch`
///
/// **For every device in the table, every requested rate and every word the windows start with,
/// [`Device::set_rate`] either answers a rate at or below the request, with the clock's enable bit
/// as it found it, the clock gated by the first store and no store outside SYS, or refuses and
/// stores nothing.** Kani's own overflow checks cover every sum, product and quotient on the way,
/// the dependency's rate chain among them.
#[kani::proof]
#[kani::unwind(9)]
fn a_rate_is_at_or_below_the_request_or_refused_with_no_store() {
    let device_index: usize = kani::any();
    kani::assume(device_index < DEVICES.len());
    let device = &DEVICES[device_index];
    let most_hertz: u64 = kani::any();
    let mut windows = RememberingWindows::new();
    match device.set_rate(&mut windows, most_hertz) {
        Ok(rate) => {
            assert!(rate.hertz <= most_hertz);
            assert_eq!(rate.after & CLOCK_ENABLE, rate.before & CLOCK_ENABLE);
            assert_eq!(windows.stores, 2);
            // The clock is gated while the divider moves.
            assert!(
                windows
                    .first_store
                    .is_some_and(|value| value & CLOCK_ENABLE == 0)
            );
        }
        Err(_) => {
            assert_eq!(windows.stores, 0);
        }
    }
}

/// Falsification: replayable `falsifications/verification.a_rate_is_refused_where_the_phase_locked_loop_2_words_give_none.patch`
///
/// **For every device in the table, every requested rate and every word the windows start with,
/// [`Device::set_rate`] refuses with the PLL2 fault's own variant and word exactly when `bus_root`
/// selects PLL2 and the syscon's word at `0x2c` has one, and a refusal stores nothing.** The bit
/// positions are written here as literals, so a wrong constant in the crate fails the proof.
#[kani::proof]
#[kani::unwind(9)]
fn a_rate_is_refused_where_the_phase_locked_loop_2_words_give_none() {
    let device_index: usize = kani::any();
    kani::assume(device_index < DEVICES.len());
    let device = &DEVICES[device_index];
    let most_hertz: u64 = kani::any();
    let mut windows = RememberingWindows::new();
    let result = device.set_rate(&mut windows, most_hertz);

    let bus_root = clock_word(WindowName::System, SYSTEM_CLOCK_BUS_ROOT.index())
        .and_then(|offset| windows.find(WindowName::System, offset))
        .map(|i| windows.words[i].2);
    let word = windows
        .find(WindowName::SystemController, 0x2c)
        .map(|i| windows.words[i].2);
    let fault = match (bus_root, word) {
        (Some(bus_root), Some(word)) if bus_root & (1 << 24) != 0 => {
            if (word >> 15) & 1 != (word >> 16) & 1 {
                Some(Error::PhaseLockedLoop2ModeInvalid { word })
            } else if (word >> 17) & 0xfff == 0 {
                Some(Error::PhaseLockedLoop2FeedbackDividerZero { word })
            } else {
                None
            }
        }
        _ => None,
    };
    match fault {
        Some(fault) => assert_eq!(result, Err(fault)),
        None => assert!(!matches!(
            result,
            Err(Error::PhaseLockedLoop2ModeInvalid { .. }
                | Error::PhaseLockedLoop2FeedbackDividerZero { .. })
        )),
    }
    if result.is_err() {
        assert_eq!(windows.stores, 0);
    }
    kani::cover!(matches!(
        result,
        Err(Error::PhaseLockedLoop2ModeInvalid { .. })
    ));
    kani::cover!(matches!(
        result,
        Err(Error::PhaseLockedLoop2FeedbackDividerZero { .. })
    ));
}

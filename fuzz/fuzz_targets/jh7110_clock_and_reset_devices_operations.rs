//! Fuzz the device table, its lookups, `Device::bring_up` and `Device::set_rate` with arbitrary
//! bases, window words, held windows, indexes, poll bounds and requested rates.

#![no_main]

use std::collections::HashMap;

use jh7110_clock_and_reset_devices::{
    DEVICES, Device, Error, Registers, USED_WINDOW_BYTES, WindowName,
};
use libfuzzer_sys::fuzz_target;

/// One input read in order; past its end every read answers 0.
struct Input<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Input<'_> {
    fn new(bytes: &[u8]) -> Input<'_> {
        Input { bytes, at: 0 }
    }

    fn byte(&mut self) -> u8 {
        let byte = self.bytes.get(self.at).copied().unwrap_or(0);
        self.at = self.at.saturating_add(1);
        byte
    }

    fn u64(&mut self) -> u64 {
        u64::from_le_bytes([
            self.byte(),
            self.byte(),
            self.byte(),
            self.byte(),
            self.byte(),
            self.byte(),
            self.byte(),
            self.byte(),
        ])
    }
}

fn slot(window: WindowName) -> usize {
    match window {
        WindowName::SystemTopGroup => 0,
        WindowName::System => 1,
        WindowName::AlwaysOn => 2,
        WindowName::SystemController => 3,
        // `WindowName` is non-exhaustive; this target holds a page for each window the crate
        // names today, so an unknown window fails here until the target grows a page for it.
        _ => panic!("unknown window"),
    }
}

fn initial_word(seed: u32, index: usize, offset: u32) -> u32 {
    let mut word =
        seed ^ (index as u32).wrapping_mul(0x9e37_79b9) ^ offset.wrapping_mul(0x85eb_ca6b);
    word ^= word >> 16;
    word = word.wrapping_mul(0x7feb_352d);
    word ^= word >> 15;
    word = word.wrapping_mul(0x846c_a68b);
    word ^ (word >> 16)
}

fn seed_of(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

/// One page per window: a word read before any store is derived from the input seed, and a store
/// stays. `held` names the windows the server holds; reads and writes record their counts.
struct FakeWindows {
    words: [HashMap<u32, u32>; 4],
    seed: u32,
    held: [bool; 4],
    reads: u32,
    writes: u32,
}

impl FakeWindows {
    fn new(seed: u32, held: u8) -> FakeWindows {
        FakeWindows {
            words: std::array::from_fn(|_| HashMap::new()),
            seed,
            held: [held & 1 != 0, held & 2 != 0, held & 4 != 0, held & 8 != 0],
            reads: 0,
            writes: 0,
        }
    }
}

impl Registers for FakeWindows {
    fn is_held(&self, window: WindowName) -> bool {
        self.held[slot(window)]
    }

    fn read(&mut self, window: WindowName, offset: u32) -> u32 {
        assert!(
            offset < USED_WINDOW_BYTES && offset.is_multiple_of(4),
            "read outside the used words: {offset:#x}"
        );
        self.reads += 1;
        let index = slot(window);
        let seed = self.seed;
        *self.words[index]
            .entry(offset)
            .or_insert_with(|| initial_word(seed, index, offset))
    }

    fn write(&mut self, window: WindowName, offset: u32, value: u32) {
        assert!(
            offset < USED_WINDOW_BYTES && offset.is_multiple_of(4),
            "write outside the used words: {offset:#x}"
        );
        assert_ne!(
            window,
            WindowName::SystemController,
            "the syscon is never written"
        );
        self.writes += 1;
        self.words[slot(window)].insert(offset, value);
    }
}

fuzz_target!(|data: &[u8]| {
    for (n, device) in DEVICES.iter().enumerate() {
        assert_ne!(device.base_physical_address, 0);
        assert!(
            DEVICES[..n]
                .iter()
                .all(|earlier| earlier.base_physical_address != device.base_physical_address),
            "two devices share a base"
        );
        assert_eq!(Device::at(device.base_physical_address), Some(device));
    }
    assert_eq!(Device::at(0), None);

    let seed = seed_of(data);
    let mut input = Input::new(data);
    let device = &DEVICES[usize::from(input.byte()) % DEVICES.len()];
    let arbitrary_base = input.u64();
    if let Some(found) = Device::at(arbitrary_base) {
        assert_eq!(found.base_physical_address, arbitrary_base);
    }

    let mut windows = FakeWindows::new(seed, input.byte());
    let index = input.byte();
    let writes_before = windows.writes;
    assert_eq!(
        device.clock(index).is_some(),
        device.read_clock(&mut windows, index).is_ok(),
        "clock and read_clock disagree at index {index}"
    );
    assert_eq!(
        device.reset(index).is_some(),
        device.read_reset(&mut windows, index).is_ok(),
        "reset and read_reset disagree at index {index}"
    );
    assert_eq!(windows.writes, writes_before, "a lookup stored a word");

    if device.is_served_by(&windows) {
        let poll_limit = u32::from(input.byte() % 8);
        let result = device.bring_up(&mut windows, poll_limit);
        let counts = match &result {
            Ok(counts) => *counts,
            Err(error) => error.counts,
        };
        assert_eq!(
            result.is_ok(),
            counts.refused == 0
                && counts.clocks_running == counts.clocks_in_plan
                && counts.resets_released == counts.resets_in_plan,
            "bring_up's Result disagrees with its Counts"
        );
        assert_eq!(counts.refused, 0, "a table step was refused");
        // A store stays in these windows, so an enable stored to the clock's own word reads back.
        assert_eq!(counts.clocks_running, counts.clocks_in_plan);
        assert!(counts.resets_released <= counts.resets_in_plan);
        assert_eq!(device.clock(index).is_some(), index < counts.clocks_in_plan);
        assert_eq!(device.reset(index).is_some(), index < counts.resets_in_plan);
    }

    let most_hertz = input.u64();
    let writes_before = windows.writes;
    let reads_before = windows.reads;
    let rate = device.set_rate(&mut windows, most_hertz);
    match &rate {
        Ok(rate) => {
            assert!(rate.hertz() <= most_hertz, "a rate exceeded the request");
            assert_eq!(
                windows.writes,
                writes_before + 2,
                "a rate did not store exactly twice"
            );
        }
        Err(_) => assert_eq!(windows.writes, writes_before, "a refusal stored a word"),
    }
    if !windows.is_held(WindowName::System) || !windows.is_held(WindowName::SystemController) {
        assert!(matches!(
            rate,
            Err(Error::NoRatedClock
                | Error::SystemWindowNotHeld
                | Error::SystemControllerWindowNotHeld)
        ));
        assert_eq!(windows.reads, reads_before, "a rate read a missing window");
    }
});

//! Monotonic UUIDv7 generation for the `generate_id` capability.
//!
//! A batch shares one generator state: the 48-bit millisecond timestamp is
//! non-decreasing and the 12-bit `rand_a` counter makes values strictly
//! increasing within the same millisecond (RFC 9562 §6.2 method 1). The
//! guarantee is intentionally limited to one call/batch; separate calls or
//! processes can share a millisecond and are ordered only by the timestamp
//! prefix. The random tail comes from the OS CSPRNG.

use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn generate_batch(count: usize) -> Result<Vec<String>, String> {
    let mut generator = Uuid7Generator::new();
    let mut ids = Vec::with_capacity(count);
    for _ in 0..count {
        ids.push(generator.next()?);
    }
    Ok(ids)
}

struct Uuid7Generator {
    started: bool,
    last_ms: u64,
    counter: u16,
}

impl Uuid7Generator {
    fn new() -> Self {
        Self {
            started: false,
            last_ms: 0,
            counter: 0,
        }
    }

    fn next(&mut self) -> Result<String, String> {
        self.next_at(now_ms())
    }

    fn next_at(&mut self, current_ms: u64) -> Result<String, String> {
        let timestamp = if !self.started {
            self.started = true;
            self.last_ms = current_ms & MASK_48;
            self.counter = 0;
            self.last_ms
        } else if current_ms > self.last_ms {
            self.last_ms = current_ms & MASK_48;
            self.counter = 0;
            self.last_ms
        } else if self.counter < MAX_COUNTER {
            self.counter += 1;
            self.last_ms
        } else {
            // Exhausted the 4096 ids for this millisecond: advance the
            // timestamp instead of emitting a smaller/duplicate value.
            self.last_ms = (self.last_ms + 1) & MASK_48;
            self.counter = 0;
            self.last_ms
        };

        let mut random = [0u8; 8];
        getrandom::getrandom(&mut random)
            .map_err(|error| format!("generate_id: OS random source unavailable: {error}"))?;

        let mut bytes = [0u8; 16];
        for (index, slot) in bytes[..6].iter_mut().enumerate() {
            let shift = 40 - 8 * index;
            *slot = ((timestamp >> shift) & 0xFF) as u8;
        }
        bytes[6] = VERSION_7 | ((self.counter >> 8) & 0x0F) as u8;
        bytes[7] = (self.counter & 0xFF) as u8;
        bytes[8..].copy_from_slice(&random);
        bytes[8] = (bytes[8] & 0x3F) | 0x80; // RFC 9562 variant 10xx.
        Ok(format_uuid(&bytes))
    }
}

const MASK_48: u64 = 0x0000_FFFF_FFFF_FFFF;
const MAX_COUNTER: u16 = 0x0FFF;
const VERSION_7: u8 = 0x70;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn format_uuid(bytes: &[u8; 16]) -> String {
    let mut text = String::with_capacity(36);
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_batch_is_strictly_increasing_and_has_version_and_variant_bits() {
        let ids = generate_batch(200).expect("uuid batch");
        assert_eq!(ids.len(), 200);
        for pair in ids.windows(2) {
            assert!(pair[0] < pair[1], "{} !< {}", pair[0], pair[1]);
        }
        for id in &ids {
            assert_eq!(id.len(), 36);
            assert_eq!(&id[14..15], "7");
            assert!(matches!(&id[19..20], "8" | "9" | "a" | "b"), "{id}");
        }
    }

    #[test]
    fn the_counter_orders_ids_inside_one_millisecond() {
        let mut generator = Uuid7Generator::new();
        let first = generator.next_at(1_700_000_000_000).unwrap();
        let second = generator.next_at(1_700_000_000_000).unwrap();
        let third = generator.next_at(1_700_000_000_000).unwrap();
        assert!(first < second && second < third);
        assert_eq!(&first[..13], &second[..13]);
        assert_eq!(&second[..13], &third[..13]);
    }

    #[test]
    fn clock_rollback_does_not_lower_the_timestamp() {
        let mut generator = Uuid7Generator::new();
        let first = generator.next_at(1_700_000_000_500).unwrap();
        let second = generator.next_at(1_700_000_000_100).unwrap();
        assert!(first < second);
        assert_eq!(&first[..13], &second[..13]);
    }

    #[test]
    fn counter_overflow_advances_the_timestamp() {
        let mut generator = Uuid7Generator::new();
        let base = generator.next_at(1_700_000_000_000).unwrap();
        let base_prefix = base[..13].to_string();
        let mut last = base;
        for _ in 0..(MAX_COUNTER as usize + 2) {
            let next = generator.next_at(1_700_000_000_000).unwrap();
            assert!(last < next, "{last} !< {next}");
            last = next;
        }
        assert!(&last[..13] > base_prefix.as_str(), "{last}");
    }
}

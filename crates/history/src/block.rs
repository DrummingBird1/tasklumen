//! One minute of the finest tier, packed. Sixty rows would take six times the room.
//!
//! The numbers are those of the other tables. First come the seconds that were measured, as bits.
//! Then each column says in which of them it has no value, and writes the others as the difference to
//! the one before. Everything takes as few bytes as it needs.

use crate::rows::Part;
use std::collections::BTreeMap;

/// How [`pack`] packs. With another list of columns or another order it has to be another number.
pub(crate) const FORMAT: i64 = 1;

/// The length of a block in seconds.
pub(crate) const MINUTE: i64 = 60;

/// `minute` is the time at which it begins. The apps are left out: they would take more room than
/// everything else.
pub(crate) fn pack(minute: i64, seconds: &BTreeMap<i64, Part>) -> Vec<u8> {
    let parts: Vec<(u32, &Part)> = seconds
        .range(minute..minute.saturating_add(MINUTE))
        .filter(|(_, part)| part.cov_ms > 0)
        .map(|(t, part)| ((t - minute) as u32, part))
        .collect();
    let measured = bits(parts.iter().map(|(second, _)| *second));
    let mut data = Vec::with_capacity(2048);
    put(&mut data, measured);
    for column in Part::COLUMNS {
        let values = parts.iter().map(|(second, part)| {
            let number = part.get(*column).map(|value| column.to_number(value));
            (*second, number)
        });
        let missing = values.clone().filter(|(_, number)| number.is_none());
        put(&mut data, bits(missing.map(|(second, _)| second)));
        let mut before = 0;
        for number in values.filter_map(|(_, number)| number) {
            let step = number - before;
            // So a small step down is a small number too.
            put(&mut data, ((step << 1) ^ (step >> 63)) as u64);
            before = number;
        }
    }
    data
}

/// The seconds of a block. `None` if it is damaged.
pub(crate) fn unpack(minute: i64, mut data: &[u8]) -> Option<Vec<Part>> {
    let measured = take(&mut data)?;
    let seconds = (0..MINUTE).filter(|second| measured >> second & 1 == 1);
    let mut parts: Vec<Part> = seconds
        .map(|second| {
            let mut part = Part::new(1, minute + second);
            part.cov_ms = 1000;
            part
        })
        .collect();
    for column in Part::COLUMNS {
        let missing = take(&mut data)?;
        let mut before = 0_i64;
        for part in &mut parts {
            if missing >> (part.t - minute) & 1 == 1 {
                continue;
            }
            let step = take(&mut data)?;
            let step = (step >> 1) as i64 ^ -((step & 1) as i64);
            before = before.checked_add(step)?;
            part.set(*column, Some(column.value_of(before)?));
        }
    }
    data.is_empty().then_some(parts)
}

fn bits(places: impl Iterator<Item = u32>) -> u64 {
    places.fold(0, |bits, place| bits | 1 << place)
}

/// Seven bits in each byte. The highest bit says that another one follows.
fn put(data: &mut Vec<u8>, mut number: u64) {
    while number >= 0x80 {
        data.push(number as u8 | 0x80);
        number >>= 7;
    }
    data.push(number as u8);
}

fn take(data: &mut &[u8]) -> Option<u64> {
    let mut number = 0;
    for shift in (0..u64::BITS).step_by(7) {
        let (first, rest) = data.split_first()?;
        *data = rest;
        number |= u64::from(first & 0x7f) << shift;
        if first & 0x80 == 0 {
            return Some(number);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE_BEGIN: i64 = 1_800_000_000;

    fn minute() -> BTreeMap<i64, Part> {
        let mut seconds = BTreeMap::new();
        for second in (0..60).filter(|second| second % 7 != 3) {
            let mut part = Part::new(1, MINUTE_BEGIN + second);
            part.cov_ms = 1000;
            for (place, column) in Part::COLUMNS.iter().enumerate() {
                let number = (second * 7919 + place as i64 * 104_729) % 10_000;
                let is_missing = place == 4 || (place as i64 + second) % 11 == 0;
                let value = column.value_of(number).filter(|_| !is_missing);
                part.set(*column, value);
            }
            seconds.insert(part.t, part);
        }
        seconds
    }

    #[test]
    fn a_minute_comes_back_as_it_was() {
        let seconds = minute();
        let data = pack(MINUTE_BEGIN, &seconds);
        let back = unpack(MINUTE_BEGIN, &data).unwrap();
        assert_eq!(back, seconds.into_values().collect::<Vec<_>>());
        assert_eq!(
            unpack(MINUTE_BEGIN, &pack(MINUTE_BEGIN, &BTreeMap::new())),
            Some(vec![])
        );
    }

    #[test]
    fn a_damaged_block_gives_nothing_wrong() {
        let data = pack(MINUTE_BEGIN, &minute());
        for length in 0..data.len() {
            assert_eq!(unpack(MINUTE_BEGIN, &data[..length]), None, "{length}");
        }
        // Not every damage can be noticed, but none may lead to a panic or an impossible value.
        for place in 0..data.len() {
            for flip in [0x01, 0x80, 0xff] {
                let mut data = data.clone();
                data[place] ^= flip;
                for part in unpack(MINUTE_BEGIN, &data).into_iter().flatten() {
                    assert!((0..60).contains(&(part.t - MINUTE_BEGIN)));
                    let mut numbers = Part::COLUMNS.iter().filter_map(|column| {
                        let number = column.to_number(part.get(*column)?);
                        Some(column.value_of(number))
                    });
                    assert!(numbers.all(|value| value.is_some()));
                }
            }
        }
        assert_eq!(unpack(MINUTE_BEGIN, &[0xff; 4000]), None);
    }

    #[test]
    fn the_columns_of_this_format_stay_as_they_are() {
        let names: Vec<_> = Part::COLUMNS.iter().map(|column| column.name()).collect();
        assert_eq!(
            names.join(" "),
            "cpu cpu_max cpu_low cpu_dpc cpu_limit mem_avail commit_mb commit_lim paging \
             paging_max disk_busy disk_busy_max disk_us disk_us_max disk_ops disk_strain disk_r \
             disk_w gpu gpu_max gpu_mem net_rx net_tx net_retx power missed"
        );
        assert_eq!(FORMAT, 1);
    }
}

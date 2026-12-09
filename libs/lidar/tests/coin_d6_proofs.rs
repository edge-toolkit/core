//! Kani proofs of the COIN-D6 packet parser and encoder, over every input of a bounded size, not chosen examples.
//!
//! Each proof holds for every value Kani's symbolic inputs can take: any bytes a serial port can deliver, cut at any
//! point, and any packet within the protocol's limits. Kani also fails a proof on any panic, arithmetic overflow or
//! out-of-bounds index the parser could reach. The proofs take `parse`, the step a `Decoder` repeats at its cursor, on
//! one packet's worth of bytes: a decoder's buffering multiplies the paths past what the solver finishes in memory,
//! and adds nothing a proof needs, since the prefix proof is what makes the decoder indifferent to how input is split.
//!
//! The bound is one packet: 13 bytes, a one-sample packet, for the byte-level proofs, and 16 for the two-sample round
//! trip, each unwound one iteration past its longest loop. Each harness's `Status` line records its last run, one
//! harness at a time with `cargo kani --harness`, on an Apple M5 Mac with 24 GB of memory.
#![cfg(test)]
#![cfg(kani)]

use et_lidar::coin_d6::{FULL_TURN, MAX_DISTANCE_MM, MAX_FREQUENCY_DHZ, Packet, Parse, Sample, parse};

/// The bytes of a packet holding one sample: a 10-byte head and a 3-byte sample.
const ONE_SAMPLE_PACKET: usize = 13;
/// The bytes of a packet holding two samples.
const TWO_SAMPLE_PACKET: usize = 16;

/// Whether `left` and `right` are the same packet, field by field.
fn same_packet(left: &Packet, right: &Packet) -> bool {
    left.starts_revolution == right.starts_revolution
        && left.frequency_dhz == right.frequency_dhz
        && left.samples.len() == right.samples.len()
        && left
            .samples
            .iter()
            .zip(&right.samples)
            .all(|(left, right)| same_sample(*left, *right))
}

/// Whether `left` and `right` are the same sample, field by field.
fn same_sample(left: Sample, right: Sample) -> bool {
    left.angle == right.angle
        && left.distance_mm == right.distance_mm
        && left.intensity == right.intensity
        && left.high_reflectivity == right.high_reflectivity
}

/// Any sample the protocol can carry.
fn any_sample() -> Sample {
    let angle: u16 = kani::any();
    let distance_mm: u16 = kani::any();
    kani::assume(angle < FULL_TURN);
    kani::assume(distance_mm <= MAX_DISTANCE_MM);
    Sample::new(angle, distance_mm, kani::any(), kani::any())
}

/// Any bytes parse without a panic, to an answer that stays within the bytes and the protocol's ranges.
///
/// A packet holds only values the protocol can carry and takes the bytes its sample count says, and any other answer
/// consumes no more bytes than there are.
///
/// Status, 2026-12-08: verified in 29 minutes, holding about 4 GB of memory.
#[kani::proof]
#[kani::unwind(14)]
fn any_bytes_parse_to_samples_in_range() {
    let bytes: [u8; ONE_SAMPLE_PACKET] = kani::any();
    match parse(&bytes) {
        Parse::Packet(packet, length) => {
            assert!(length <= ONE_SAMPLE_PACKET);
            assert!(length == 10 + 3 * packet.samples.len());
            assert!(packet.frequency_dhz <= MAX_FREQUENCY_DHZ);
            assert!(!packet.samples.is_empty());
            for sample in &packet.samples {
                assert!(sample.angle < FULL_TURN);
                assert!(sample.distance_mm <= MAX_DISTANCE_MM);
            }
        }
        Parse::Noise(length) => {
            assert!(length >= 1 && length <= ONE_SAMPLE_PACKET);
        }
        Parse::Corrupt => {
            assert!(bytes.starts_with(&[0xAA, 0x55]));
        }
        _ => {}
    }
}

/// More bytes never change what a prefix of them parses to, unless the prefix was too short to tell.
///
/// A packet or a corrupt header stays one, and noise only grows. So a decoder fed the bytes in pieces decodes what it
/// would whole.
///
/// Status, 2026-12-09: unverified, never finished. On 2026-12-08 it was stopped at a 30-minute limit while the SAT
/// solver was still running, and on 2026-12-09 it was stopped a minute in because swap had filled.
#[kani::proof]
#[kani::unwind(14)]
fn a_prefix_parses_as_the_whole_does_or_asks_for_more() {
    let bytes: [u8; ONE_SAMPLE_PACKET] = kani::any();
    let cut: usize = kani::any();
    kani::assume(cut <= ONE_SAMPLE_PACKET);
    let Some(prefix) = bytes.get(..cut) else {
        return;
    };
    match (parse(prefix), parse(&bytes)) {
        (Parse::Incomplete, _) | (Parse::Corrupt, Parse::Corrupt) => {}
        (Parse::Packet(part, part_length), Parse::Packet(whole, whole_length)) => {
            assert!(part_length == whole_length);
            assert!(same_packet(&part, &whole));
        }
        (Parse::Noise(part), Parse::Noise(whole)) => {
            assert!(part <= whole);
        }
        _ => panic!("a prefix parsed to an answer the whole bytes contradict"),
    }
}

/// Check a packet of `samples`, its flags any the protocol can carry, encodes to `LENGTH` bytes that parse back to it.
fn round_trips<const LENGTH: usize>(samples: Vec<Sample>) {
    let frequency_dhz: u8 = kani::any();
    kani::assume(frequency_dhz <= MAX_FREQUENCY_DHZ);
    let packet = Packet::new(kani::any(), frequency_dhz, samples);

    let encoded = packet.encode().unwrap_or_default();
    let Ok(bytes) = <[u8; LENGTH]>::try_from(encoded.as_slice()) else {
        panic!("the packet did not encode to {LENGTH} bytes");
    };
    let Parse::Packet(decoded, length) = parse(&bytes) else {
        panic!("an encoded packet did not parse as one");
    };
    assert!(length == LENGTH);
    assert!(same_packet(&decoded, &packet));
}

/// Any one-sample packet the protocol can carry, as a revolution's first is, encodes and parses back to itself.
///
/// Status, 2026-12-08: verified, 0 of 1454 checks failing, in 6.2 hours of wall time but 57 minutes of CPU: the
/// machine was swapping, which starved the solver for most of the run. It peaked near 7 GB of memory.
#[kani::proof]
#[kani::unwind(14)]
fn every_one_sample_packet_parses_back_to_itself() {
    round_trips::<ONE_SAMPLE_PACKET>(vec![any_sample()]);
}

/// Any two-sample packet the protocol can carry encodes and parses back to itself.
///
/// That covers both angles, which are the only ones the protocol sends, and each sample's distance, intensity and
/// reflectivity flag, whichever way the angles wrap.
///
/// Status, 2026-12-08: unverified. CBMC ran out of memory 34 minutes in, while the SAT solver was running.
#[kani::proof]
#[kani::unwind(17)]
fn every_two_sample_packet_parses_back_to_itself() {
    round_trips::<TWO_SAMPLE_PACKET>(vec![any_sample(), any_sample()]);
}

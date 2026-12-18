//! Property tests of the COIN-D6 parser, encoder and decoder, over random inputs far longer than a Kani proof reaches.
//!
//! The Kani proofs cover every input of one packet's size, but only run by hand. These run in every test pass, on byte
//! streams of many packets amid noise, cut at random points: the decoder's buffering, which the proofs leave out, is
//! what they exercise most. A failure is shrunk to the smallest input proptest finds that still fails.
#![cfg(test)]

use et_lidar::coin_d6::{Decoder, FULL_TURN, MAX_DISTANCE_MM, MAX_FREQUENCY_DHZ, Packet, Parse, Sample, parse};
use pretty_assertions::assert_eq;
use proptest::collection::vec;
use proptest::prelude::{Just, Strategy, any, prop_oneof, proptest};
use proptest::sample::Index;

/// The first byte of a packet's header, which noise around the packets never holds, so it never starts a false one.
const SYNC_FIRST: u8 = 0xAA;
/// A packet's header.
const SYNC: [u8; 2] = [SYNC_FIRST, 0x55];

/// Any sample the protocol can carry.
#[expect(
    clippy::single_call_fn,
    reason = "names what a packet's samples range over, beside the other strategies"
)]
fn any_sample() -> impl Strategy<Value = Sample> {
    (0..FULL_TURN, 0..=MAX_DISTANCE_MM, any::<u8>(), any::<bool>()).prop_map(
        |(angle, distance_mm, intensity, high_reflectivity)| {
            Sample::new(angle, distance_mm, intensity, high_reflectivity)
        },
    )
}

/// Any packet the protocol can carry, of every sample count it allows.
fn any_packet() -> impl Strategy<Value = Packet> {
    (any::<bool>(), 0..=MAX_FREQUENCY_DHZ, vec(any_sample(), 1..=255))
        .prop_map(|(starts_revolution, frequency_dhz, samples)| Packet::new(starts_revolution, frequency_dhz, samples))
}

/// Bytes that start no header anywhere in them, whatever bytes come before or after.
#[expect(
    clippy::single_call_fn,
    reason = "names what lies between packets, beside the other strategies"
)]
fn noise() -> impl Strategy<Value = Vec<u8>> {
    vec(
        any::<u8>().prop_filter("a header's first byte", |byte| *byte != SYNC_FIRST),
        0..24,
    )
}

/// Packets, each after a run of noise.
fn packets_amid_noise() -> impl Strategy<Value = Vec<(Vec<u8>, Packet)>> {
    vec((noise(), any_packet()), 0..6)
}

/// Any bytes, often holding headers, so the parser meets corrupt packets and noise of every shape, not only noise.
fn any_bytes() -> impl Strategy<Value = Vec<u8>> {
    let byte = prop_oneof![any::<u8>(), Just(SYNC_FIRST), Just(SYNC[1])];
    vec(byte, 0..96)
}

/// Where to cut a stream of `length` bytes into the pieces a serial port might deliver them in.
fn cuts(indices: &[Index], length: usize) -> Vec<usize> {
    let mut cuts: Vec<usize> = indices
        .iter()
        .map(|index| index.index(length.saturating_add(1)))
        .collect();
    cuts.sort_unstable();
    cuts
}

/// What a decoder makes of `bytes` pushed in the pieces `cuts` makes of them: its packets, then its two counts.
fn decode_in_pieces(bytes: &[u8], cuts: &[usize]) -> (String, u64, u64) {
    let mut decoder = Decoder::default();
    let mut packets = Vec::new();
    let mut start = 0;
    for &end in cuts.iter().chain(std::iter::once(&bytes.len())) {
        packets.extend(decoder.push(bytes.get(start..end).unwrap_or_default()));
        start = end;
    }
    (
        format!("{packets:?}"),
        decoder.skipped_bytes(),
        decoder.rejected_packets(),
    )
}

/// The bytes of `stream`, each run of noise followed by its packet's encoding.
fn encode_stream(stream: &[(Vec<u8>, Packet)]) -> Vec<u8> {
    stream
        .iter()
        .flat_map(|(noise, packet)| noise.iter().copied().chain(packet.encode().unwrap()))
        .collect()
}

proptest! {
    /// Any bytes parse without a panic, to an answer that stays within the bytes and the protocol's ranges.
    #[test]
    fn any_bytes_parse_to_an_answer_within_them_and_the_protocol(bytes in any_bytes()) {
        match parse(&bytes) {
            Parse::Packet(packet, length) => {
                assert!(length <= bytes.len());
                let packet_length = packet.samples.len().checked_mul(3).and_then(|body| body.checked_add(10));
                assert_eq!(Some(length), packet_length);
                assert!(packet.frequency_dhz <= MAX_FREQUENCY_DHZ);
                assert!(!packet.samples.is_empty());
                for sample in &packet.samples {
                    assert!(sample.angle < FULL_TURN);
                    assert!(sample.distance_mm <= MAX_DISTANCE_MM);
                }
            }
            Parse::Noise(length) => assert!(length >= 1 && length <= bytes.len()),
            Parse::Corrupt => assert!(bytes.starts_with(&SYNC)),
            Parse::Incomplete | _ => {},
        }
    }

    /// More bytes never change what a prefix of them parses to, unless the prefix was too short to tell.
    #[test]
    fn a_prefix_parses_as_the_whole_does_or_asks_for_more(bytes in any_bytes(), cut in any::<Index>()) {
        let prefix = &bytes[..cut.index(bytes.len().saturating_add(1))];
        match (parse(prefix), parse(&bytes)) {
            (Parse::Incomplete, _) | (Parse::Corrupt, Parse::Corrupt) => {}
            (Parse::Packet(part, part_length), Parse::Packet(whole, whole_length)) => {
                assert_eq!(part_length, whole_length);
                assert_eq!(format!("{part:?}"), format!("{whole:?}"));
            }
            (Parse::Noise(part), Parse::Noise(whole)) => assert!(part <= whole),
            (part, whole) => panic!("a prefix parsed to {part:?}, which the whole bytes' {whole:?} contradicts"),
        }
    }

    /// Any packet the protocol can carry encodes and parses back to itself, but for the angles it spaces evenly.
    ///
    /// Only the first and last samples' angles are sent, so those come back as they were, and everything else in every
    /// sample does too. Encoding the packet that comes back gives the same bytes.
    #[test]
    fn every_packet_parses_back_to_itself(packet in any_packet()) {
        let bytes = packet.encode().unwrap();
        let Parse::Packet(decoded, length) = parse(&bytes) else {
            panic!("an encoded packet did not parse as one");
        };
        assert_eq!(length, bytes.len());
        assert_eq!(decoded.starts_revolution, packet.starts_revolution);
        assert_eq!(decoded.frequency_dhz, packet.frequency_dhz);
        let angles = |packet: &Packet| packet.samples.first().zip(packet.samples.last()).map(|(first, last)| {
            (first.angle, last.angle)
        });
        assert_eq!(angles(&decoded), angles(&packet));
        let rest = |packet: &Packet| -> Vec<(u16, u8, bool)> {
            packet
                .samples
                .iter()
                .map(|sample| (sample.distance_mm, sample.intensity, sample.high_reflectivity))
                .collect()
        };
        assert_eq!(rest(&decoded), rest(&packet));
        assert_eq!(decoded.encode().unwrap(), bytes);
    }

    /// Packets amid noise decode, however the stream is cut, to those packets, every byte of noise counted as skipped.
    #[test]
    fn a_decoder_finds_every_packet_amid_noise(stream in packets_amid_noise(), indices in vec(any::<Index>(), 0..8)) {
        let bytes = encode_stream(&stream);
        let (packets, skipped, rejected) = decode_in_pieces(&bytes, &cuts(&indices, bytes.len()));
        let expected: Vec<Packet> = stream
            .iter()
            .map(|(_, packet)| {
                let Parse::Packet(decoded, _) = parse(&packet.encode().unwrap()) else {
                    panic!("an encoded packet did not parse as one");
                };
                decoded
            })
            .collect();
        assert_eq!(packets, format!("{expected:?}"));
        let noise: usize = stream.iter().map(|(noise, _)| noise.len()).sum();
        assert_eq!(skipped, u64::try_from(noise).unwrap());
        assert_eq!(rejected, 0);
    }

    /// Any bytes decode to the same packets and counts in pieces as they do whole.
    #[test]
    fn how_the_bytes_are_cut_changes_nothing_a_decoder_makes_of_them(
        bytes in any_bytes(),
        stream in packets_amid_noise(),
        indices in vec(any::<Index>(), 0..8),
    ) {
        let mut bytes = bytes;
        bytes.extend(encode_stream(&stream));
        assert_eq!(decode_in_pieces(&bytes, &cuts(&indices, bytes.len())), decode_in_pieces(&bytes, &[]));
    }
}

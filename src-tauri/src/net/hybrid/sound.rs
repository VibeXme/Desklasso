//! The computer's sound on its way to guests: Opus, with copies of the last frames in every
//! packet, so a lost packet costs nothing. Uncompressed it took 1.6 Mbit/s and each loss was a click.
use crate::protocol::{AudioCodec, AudioPacket, AudioPacketHeader};
use bytes::{BufMut, Bytes, BytesMut};
use opus1::{Application, Bitrate, Channels, OpusEncoder, SampleRate};
use std::{collections::VecDeque, num::NonZeroU32};

/// 10 ms at 48 kHz, the size computer sound is captured in, so packing it adds no wait.
pub(crate) const FRAME: usize = 480;
pub(crate) const FRAME_US: u64 = 10_000;
/// Frames repeated in later packets: this many in a row can be lost without a gap.
const COPIES: usize = 2;
/// Larger packets would be split on some links, and one lost piece loses both.
const MOST_BYTES: usize = 1_000;

/// What a guest can play (`ClientCapabilities::sound`). Later versions may count on.
pub(crate) const PLAIN: u8 = 0;
/// A web browser: one Opus frame a packet, on the WebRTC sound track.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const OPUS: u8 = 1;
pub(crate) const OPUS_COPIES: u8 = 2;

/// Turns the captured samples into Opus frames.
#[derive(Default)]
pub(crate) struct Compressor {
    encoder: Option<(u8, OpusEncoder)>,
    samples: Vec<f32>,
    seq: u32,
    stamp: Option<u64>,
}

impl Compressor {
    pub(crate) fn add(&mut self, packet: &AudioPacket, kbps: u16) -> Option<AudioPacket> {
        let channels = packet.header.channels;
        if packet.header.codec != AudioCodec::PcmI16 as u8 || !matches!(channels, 1 | 2) {
            return None;
        }
        if self.encoder.as_ref().is_none_or(|(now, _)| *now != channels) {
            let layout = if channels == 1 { Channels::Mono } else { Channels::Stereo };
            let mut encoder = OpusEncoder::new(SampleRate::Hz48000, layout, Application::RestrictedLowDelay).ok()?;
            encoder.set_bitrate(Bitrate::BitsPerSecond(NonZeroU32::new(u32::from(kbps.clamp(32, 320)) * 1_000)?));
            // A game needs the processor more; at these bitrates the difference can't be heard.
            let _ = encoder.set_complexity(5);
            self.encoder = Some((channels, encoder));
            self.samples.clear();
        }
        self.samples.extend(packet.payload.chunks_exact(2).map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32_768.0));
        let size = FRAME * usize::from(channels);
        if self.samples.len() < size {
            return None;
        }
        let mut out = [0; 1_275];
        let length = self.encoder.as_mut()?.1.encode(&self.samples[..size], FRAME, &mut out);
        self.samples.drain(..size);
        // Even steps, as browsers place sound by its stamp. A pause in the sound moves them on.
        let taken = packet.header.timestamp_us;
        let next = self.stamp.map_or(taken, |last| last + FRAME_US);
        let stamp = if next.abs_diff(taken) > 40_000 { taken } else { next };
        self.stamp = Some(stamp);
        self.seq = self.seq.wrapping_add(1);
        Some(AudioPacket {
            header: AudioPacketHeader { codec: AudioCodec::Opus as u8, seq: self.seq, timestamp_us: stamp, ..packet.header },
            payload: Bytes::copy_from_slice(&out[..length.ok()?]),
        })
    }
}

/// Adds the last frames to each new one, for one guest.
#[derive(Default)]
pub(crate) struct Copies(VecDeque<AudioPacket>);

impl Copies {
    /// `[count][length of each older frame][older frames, oldest first][this frame]`
    pub(crate) fn pack(&mut self, packet: AudioPacket) -> AudioPacket {
        // Only an unbroken run can be told apart by position.
        if self.0.back().is_some_and(|last| last.header.seq.wrapping_add(1) != packet.header.seq || last.header.channels != packet.header.channels) {
            self.0.clear();
        }
        let mut room = MOST_BYTES.saturating_sub(packet.payload.len());
        let fit = self.0.iter().rev().take_while(|older| {
            let fits = older.payload.len() <= room;
            room = room.saturating_sub(older.payload.len());
            fits
        }).count();
        let older = self.0.range(self.0.len() - fit..);
        let mut payload = BytesMut::with_capacity(MOST_BYTES + 8);
        payload.put_u8(fit as u8);
        older.clone().for_each(|frame| payload.put_u16(frame.payload.len() as u16));
        older.for_each(|frame| payload.extend_from_slice(&frame.payload));
        payload.extend_from_slice(&packet.payload);
        let header = AudioPacketHeader { codec: AudioCodec::OpusCopies as u8, ..packet.header };
        self.0.push_back(packet);
        if self.0.len() > COPIES {
            self.0.pop_front();
        }
        AudioPacket { header, payload: payload.freeze() }
    }
}

/// Takes the packets apart again and gives every frame once, in order.
#[derive(Default)]
pub(crate) struct Unpacker(Option<u32>);

impl Unpacker {
    pub(crate) fn unpack(&mut self, packet: AudioPacket) -> Vec<AudioPacket> {
        if packet.header.codec != AudioCodec::OpusCopies as u8 {
            return vec![packet];
        }
        let mut frames = split(&packet).unwrap_or_default();
        frames.retain(|frame| {
            let new = self.0.is_none_or(|last| (1..1 << 31).contains(&frame.header.seq.wrapping_sub(last)));
            if new {
                self.0 = Some(frame.header.seq);
            }
            new
        });
        frames
    }
}

fn split(packet: &AudioPacket) -> Option<Vec<AudioPacket>> {
    let bytes = &packet.payload;
    let count = usize::from(*bytes.first()?);
    let mut at = 1 + count * 2;
    let mut frames = Vec::with_capacity(count.min(8) + 1);
    let mut add = |payload: Bytes, age: u32| {
        frames.push(AudioPacket {
            header: AudioPacketHeader {
                codec: AudioCodec::Opus as u8,
                seq: packet.header.seq.wrapping_sub(age),
                timestamp_us: packet.header.timestamp_us.saturating_sub(u64::from(age) * FRAME_US),
                ..packet.header
            },
            payload,
        });
    };
    for (index, length) in bytes.get(1..at)?.chunks_exact(2).enumerate() {
        let end = at + usize::from(u16::from_be_bytes([length[0], length[1]]));
        bytes.get(at..end)?;
        add(bytes.slice(at..end), (count - index) as u32);
        at = end;
    }
    add(bytes.slice(at..), 0);
    Some(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(seq: u32, size: usize) -> AudioPacket {
        let header = AudioPacketHeader { codec: AudioCodec::Opus as u8, flags: 0, channels: 2, seq, timestamp_us: u64::from(seq) * FRAME_US };
        AudioPacket { header, payload: Bytes::from(vec![seq as u8; size]) }
    }

    #[test]
    fn two_lost_packets_in_a_row_cost_nothing() {
        let (mut copies, mut unpacker) = (Copies::default(), Unpacker::default());
        let mut heard = Vec::new();
        for seq in 1..=20 {
            let packet = copies.pack(frame(seq, 100 + seq as usize));
            if ![5, 6, 11].contains(&seq) {
                let sent = AudioPacket::decode(&packet.encode()).unwrap();
                heard.extend(unpacker.unpack(sent.clone()));
                assert!(unpacker.unpack(sent).is_empty(), "the network's own copies are dropped");
            }
        }
        assert_eq!(heard, (1..=20).map(|seq| frame(seq, 100 + seq as usize)).collect::<Vec<_>>());
    }

    #[test]
    fn large_frames_go_with_fewer_copies_and_damage_is_ignored() {
        let mut copies = Copies::default();
        copies.pack(frame(1, 400));
        copies.pack(frame(2, 400));
        let third = copies.pack(frame(3, 400));
        assert_eq!(third.payload[0], 1);
        assert_eq!(Unpacker::default().unpack(third.clone()), [frame(2, 400), frame(3, 400)]);
        for bad in [&[][..], &[9], &[1, 0xff, 0xff, 1]] {
            assert!(Unpacker::default().unpack(AudioPacket { payload: Bytes::copy_from_slice(bad), ..third.clone() }).is_empty());
        }
    }
}

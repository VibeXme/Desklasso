//! Writes received video and Opus sound into a Matroska file, without encoding anything again.

use crate::protocol::VideoCodec;
use std::io::{Seek, SeekFrom, Write};

const VIDEO: u8 = 1;
const SOUND: u8 = 2;
/// Every this long, or at a keyframe, a new cluster starts. A crash loses at most this much.
const CLUSTER_MS: u64 = 1_000;

/// The parts of an Annex B access unit, without start codes.
fn nals(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i..i + 3] == [0, 0, 1] {
            starts.push(i);
            i += 3;
        } else {
            i += 1;
        }
    }
    let ends = starts.iter().skip(1).copied().chain([data.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(start, end)| {
            let nal = &data[start + 3..end];
            // The zero before a four-byte start code belongs to that start code.
            &nal[..nal.iter().rposition(|byte| *byte != 0).map_or(0, |last| last + 1)]
        })
        .filter(|nal| !nal.is_empty())
        .collect()
}

/// The parts of an AV1 temporal unit as (type, whole part, body).
fn obus(data: &[u8]) -> Vec<(u8, &[u8], &[u8])> {
    let mut parts = Vec::new();
    let mut at = 0;
    while let Some(&header) = data.get(at) {
        let mut body = at + 1 + usize::from(header & 4 != 0);
        let mut size = data.len().saturating_sub(body);
        if header & 2 != 0 {
            let Some((value, next)) = crate::encoder::read_leb128(data, body) else { break };
            (size, body) = (value, next);
        }
        let Some(end) = body.checked_add(size).filter(|end| *end <= data.len()) else { break };
        parts.push(((header >> 3) & 15, &data[at..end], &data[body..end]));
        at = end;
    }
    parts
}

fn hevc(codec: VideoCodec) -> bool {
    matches!(codec, VideoCodec::Hevc | VideoCodec::HevcMain10 | VideoCodec::Hevc444)
}

/// What a player needs before the first picture. `None` when the unit does not carry it.
pub fn decoder_setup(codec: VideoCodec, unit: &[u8]) -> Option<Vec<u8>> {
    let prefixed = |nal: &[u8]| -> Option<Vec<u8>> { Some([&u16::try_from(nal.len()).ok()?.to_be_bytes(), nal].concat()) };
    if codec == VideoCodec::Av1 {
        let parts = obus(unit);
        let (_, whole, body) = parts.iter().find(|(kind, ..)| *kind == 1)?;
        let bit = |at: usize| body.get(at / 8).map(|byte| u32::from(byte >> (7 - at % 8)) & 1);
        let bits = |at: usize, count: usize| (at..at + count).try_fold(0, |value, at| Some(value << 1 | bit(at)?));
        let profile = bits(0, 3)?;
        // Level and tier follow only a few flags, unless timing information comes first.
        let (level, tier) = if bits(4, 2)? == 0 {
            let level = bits(24, 5)?;
            (level, if level > 7 { bits(29, 1)? } else { 0 })
        } else {
            (31, 0)
        };
        let mut setup = vec![0x81, (profile << 5 | level) as u8, (tier << 7 | 0b1100) as u8, 0];
        setup.extend_from_slice(whole);
        return Some(setup);
    }
    let nals = nals(unit);
    let kind = |nal: &[u8]| if hevc(codec) { (nal[0] >> 1) & 63 } else { nal[0] & 31 };
    let of = |wanted: u8| nals.iter().copied().filter(|nal| kind(nal) == wanted).collect::<Vec<_>>();
    if !hevc(codec) {
        let (sps, pps) = (of(7), of(8));
        let first = *sps.first().filter(|sps| sps.len() > 4)?;
        let mut setup = vec![1, first[1], first[2], first[3], 0xff, 0xe0 | sps.len() as u8];
        for nal in &sps {
            setup.extend(prefixed(nal)?);
        }
        setup.push(pps.len() as u8);
        for nal in &pps {
            setup.extend(prefixed(nal)?);
        }
        if matches!(first[1], 100 | 110 | 122 | 144) {
            setup.extend([0xfd, 0xf8, 0xf8, 0]); // 4:2:0, 8 bits: all the host sends as H.264
        }
        return (!pps.is_empty()).then_some(setup);
    }
    let sets = [32, 33, 34].map(|wanted| (wanted, of(wanted)));
    if sets.iter().any(|(_, nals)| nals.is_empty()) {
        return None;
    }
    // Profile, tier and level sit after the two-byte header and one more byte.
    let mut plain = Vec::with_capacity(24);
    for byte in sets[1].1[0].iter().take(24) {
        if !(*byte == 3 && plain.ends_with(&[0, 0])) {
            plain.push(*byte);
        }
    }
    let mut setup = vec![1];
    setup.extend(plain.get(3..15)?);
    let chroma = if codec == VideoCodec::Hevc444 { 3 } else { 1 };
    let depth = if codec == VideoCodec::HevcMain10 { 2 } else { 0 };
    setup.extend([0xf0, 0, 0xfc, 0xfc | chroma, 0xf8 | depth, 0xf8 | depth, 0, 0, 0x0f, 3]);
    for (kind, nals) in sets {
        setup.push(0x80 | kind);
        setup.extend((nals.len() as u16).to_be_bytes());
        for nal in nals {
            setup.extend(prefixed(nal)?);
        }
    }
    Some(setup)
}

/// The unit as Matroska stores it: length-prefixed, without what `decoder_setup` holds.
fn stored(codec: VideoCodec, unit: &[u8]) -> Vec<u8> {
    if codec == VideoCodec::Av1 {
        return obus(unit).into_iter().filter(|(kind, ..)| *kind != 2).flat_map(|(_, whole, _)| whole).copied().collect();
    }
    let mut out = Vec::with_capacity(unit.len() + 16);
    for nal in nals(unit) {
        let skip = if hevc(codec) { (32..=35).contains(&((nal[0] >> 1) & 63)) } else { (7..=9).contains(&(nal[0] & 31)) };
        if !skip {
            out.extend((nal.len() as u32).to_be_bytes());
            out.extend_from_slice(nal);
        }
    }
    out
}

/// One element. Sizes always take eight bytes, so nothing moves when they are filled in later.
fn element(id: u32, body: &[u8]) -> Vec<u8> {
    let id = id.to_be_bytes();
    let skip = id.iter().take_while(|byte| **byte == 0).count();
    [&id[skip..], &size(body.len() as u64), body].concat()
}

fn size(length: u64) -> [u8; 8] {
    (1 << 56 | length).to_be_bytes()
}

fn number(id: u32, value: u64) -> Vec<u8> {
    element(id, &value.to_be_bytes())
}

pub struct Matroska<W: Write + Seek> {
    out: W,
    codec: VideoCodec,
    segment: u64,
    seek_at: u64,
    duration_at: u64,
    /// The open cluster: when it began and its blocks.
    cluster: Option<(u64, Vec<u8>)>,
    cues: Vec<u8>,
    keyframe: bool,
    last: u64,
}

impl<W: Write + Seek> Matroska<W> {
    pub fn new(mut out: W, codec: VideoCodec, setup: &[u8], width: u16, height: u16) -> std::io::Result<Self> {
        let header = [
            number(0x4286, 1),
            number(0x42F7, 1),
            number(0x42F2, 4),
            number(0x42F3, 8),
            element(0x4282, b"matroska"),
            number(0x4287, 4),
            number(0x4285, 2),
        ]
        .concat();
        out.write_all(&element(0x1A45_DFA3, &header))?;
        // Unknown length until it is finished: a file cut short still plays.
        out.write_all(&[0x18, 0x53, 0x80, 0x67, 1, 255, 255, 255, 255, 255, 255, 255])?;
        let segment = out.stream_position()?;
        // Where the index is, filled in at the end.
        let seek = element(0x4DBB, &[element(0x53AB, &0x1C53_BB6Bu32.to_be_bytes()), number(0x53AC, 0)].concat());
        out.write_all(&element(0x114D_9B74, &seek))?;
        let seek_at = out.stream_position()? - 8;
        let info = [
            number(0x2AD7B1, 1_000_000),
            element(0x4D80, b"Desklasso"),
            element(0x5741, b"Desklasso"),
            element(0x4489, &0f64.to_be_bytes()),
        ]
        .concat();
        out.write_all(&element(0x1549_A966, &info))?;
        let duration_at = out.stream_position()? - 8;
        let name: &[u8] = match codec {
            VideoCodec::Av1 => b"V_AV1",
            VideoCodec::H264 => b"V_MPEG4/ISO/AVC",
            _ => b"V_MPEGH/ISO/HEVC",
        };
        let video = [
            number(0xD7, VIDEO.into()),
            number(0x73C5, VIDEO.into()),
            number(0x83, 1),
            number(0x9C, 0),
            element(0x86, name),
            element(0x63A2, setup),
            element(0xE0, &[number(0xB0, width.into()), number(0xBA, height.into())].concat()),
        ]
        .concat();
        let sound = [
            number(0xD7, SOUND.into()),
            number(0x73C5, SOUND.into()),
            number(0x83, 2),
            number(0x9C, 0),
            element(0x86, b"A_OPUS"),
            number(0x56BB, 80_000_000),
            // Version 1, two channels, nothing to skip, 48 kHz.
            element(0x63A2, b"OpusHead\x01\x02\x00\x00\x80\xbb\x00\x00\x00\x00\x00"),
            element(0xE1, &[element(0xB5, &48_000f64.to_be_bytes()), number(0x9F, 2)].concat()),
        ]
        .concat();
        out.write_all(&element(0x1654_AE6B, &[element(0xAE, &video), element(0xAE, &sound)].concat()))?;
        Ok(Self { out, codec, segment, seek_at, duration_at, cluster: None, cues: Vec::new(), keyframe: false, last: 0 })
    }

    pub fn video(&mut self, at_ms: u64, keyframe: bool, unit: &[u8]) -> std::io::Result<()> {
        let unit = stored(self.codec, unit);
        self.block(VIDEO, at_ms, keyframe, &unit)
    }

    pub fn sound(&mut self, at_ms: u64, packet: &[u8]) -> std::io::Result<()> {
        self.block(SOUND, at_ms, true, packet)
    }

    fn block(&mut self, track: u8, at_ms: u64, keyframe: bool, data: &[u8]) -> std::io::Result<()> {
        let index = keyframe && track == VIDEO;
        if self.cluster.as_ref().is_some_and(|(start, _)| index || at_ms >= start + CLUSTER_MS) {
            self.end_cluster()?;
        }
        self.last = self.last.max(at_ms);
        let (start, blocks) = self.cluster.get_or_insert_with(|| (at_ms, Vec::new()));
        self.keyframe |= index;
        // Sound may be a little older than the picture that started the cluster.
        let offset = (at_ms as i64 - *start as i64).clamp(i16::MIN.into(), i16::MAX.into()) as i16;
        blocks.push(0xA3);
        blocks.extend(size(data.len() as u64 + 4));
        blocks.push(0x80 | track);
        blocks.extend(offset.to_be_bytes());
        blocks.push(u8::from(keyframe) << 7);
        blocks.extend_from_slice(data);
        Ok(())
    }

    fn end_cluster(&mut self) -> std::io::Result<()> {
        let Some((start, blocks)) = self.cluster.take() else { return Ok(()) };
        if std::mem::take(&mut self.keyframe) {
            let place = self.out.stream_position()? - self.segment;
            let position = element(0xB7, &[number(0xF7, VIDEO.into()), number(0xF1, place)].concat());
            self.cues.extend(element(0xBB, &[number(0xB3, start), position].concat()));
        }
        self.out.write_all(&element(0x1F43_B675, &[number(0xE7, start), blocks].concat()))
    }

    /// Adds the length and the index players jump with.
    pub fn finish(mut self) -> std::io::Result<()> {
        self.end_cluster()?;
        let index = self.out.stream_position()?;
        self.out.write_all(&element(0x1C53_BB6B, &self.cues))?;
        let end = self.out.stream_position()?;
        self.out.seek(SeekFrom::Start(self.segment - 8))?;
        self.out.write_all(&size(end - self.segment))?;
        self.out.seek(SeekFrom::Start(self.seek_at))?;
        self.out.write_all(&(index - self.segment).to_be_bytes())?;
        self.out.seek(SeekFrom::Start(self.duration_at))?;
        self.out.write_all(&(self.last as f64).to_be_bytes())?;
        self.out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// Reads the elements in `data`, going into the ones that hold others.
    fn read(data: &[u8], found: &mut Vec<(u32, Vec<u8>)>) {
        let mut at = 0;
        while at < data.len() {
            let width = data[at].leading_zeros() as usize + 1;
            let id = data[at..at + width].iter().fold(0, |id, byte| id << 8 | u32::from(*byte));
            at += width;
            let length = (u64::from_be_bytes(data[at..at + 8].try_into().unwrap()) & ((1 << 56) - 1)) as usize;
            at += 8;
            let body = &data[at..at + length];
            found.push((id, body.to_vec()));
            if matches!(id, 0x1853_8067 | 0x1654_AE6B | 0xAE | 0x1F43_B675 | 0x1C53_BB6B | 0xBB | 0xB7 | 0x114D_9B74 | 0x4DBB | 0x1549_A966) {
                read(body, found);
            }
            at += length;
        }
        assert_eq!(at, data.len());
    }

    #[test]
    fn a_finished_file_holds_every_picture_and_a_correct_index() {
        let key = [&[0, 0, 0, 1, 0x67, 77, 0, 40, 9][..], &[0, 0, 0, 1, 0x68, 5], &[0, 0, 1, 0x65, 1, 2, 3]].concat();
        let setup = decoder_setup(VideoCodec::H264, &key).unwrap();
        assert_eq!(setup, [1, 77, 0, 40, 0xff, 0xe1, 0, 5, 0x67, 77, 0, 40, 9, 1, 0, 2, 0x68, 5]);
        let mut file = Cursor::new(Vec::new());
        let mut out = Matroska::new(&mut file, VideoCodec::H264, &setup, 640, 360).unwrap();
        out.video(0, true, &key).unwrap();
        out.sound(5, &[7, 7]).unwrap();
        out.video(16, false, &[0, 0, 1, 0x41, 9]).unwrap();
        out.video(3_000, true, &key).unwrap();
        out.finish().unwrap();
        let bytes = file.into_inner();
        let mut found = Vec::new();
        read(&bytes, &mut found);
        let all = |wanted: u32| found.iter().filter(|(id, _)| *id == wanted).map(|(_, body)| body.clone()).collect::<Vec<_>>();
        let blocks = all(0xA3);
        assert_eq!(blocks[0], [0x81, 0, 0, 0x80, 0, 0, 0, 4, 0x65, 1, 2, 3]);
        assert_eq!(blocks[1], [0x82, 0, 5, 0x80, 7, 7]);
        assert_eq!(blocks[2], [0x81, 0, 16, 0, 0, 0, 0, 2, 0x41, 9]);
        assert_eq!(blocks.len(), 4);
        assert_eq!(all(0x4489)[0], 3_000f64.to_be_bytes());
        // Every index entry, and the entry that names the index, points at what it says.
        let segment = bytes.windows(4).position(|at| at == [0x18, 0x53, 0x80, 0x67]).unwrap() + 12;
        let points_at = |place: &[u8], id: u32| {
            let place = segment + u64::from_be_bytes(place.try_into().unwrap()) as usize;
            assert_eq!(bytes[place..place + 4], id.to_be_bytes());
        };
        assert_eq!(all(0xF1).len(), 2);
        all(0xF1).iter().for_each(|place| points_at(place, 0x1F43_B675));
        points_at(&all(0x53AC)[0], 0x1C53_BB6B);
    }

    #[test]
    fn hevc_and_av1_setups_carry_profile_and_level() {
        // VPS, SPS (with escaped zero runs in its profile), PPS, picture.
        let sps = [0x42, 1, 1, 1, 0x60, 0, 0, 3, 0, 0x90, 0, 0, 3, 0, 0, 3, 0, 0x7b, 0xa0];
        let key = [&[0, 0, 0, 1, 0x40, 1, 5][..], &[0, 0, 0, 1], &sps, &[0, 0, 0, 1, 0x44, 1, 6], &[0, 0, 1, 0x26, 1, 8]].concat();
        let setup = decoder_setup(VideoCodec::Hevc, &key).unwrap();
        assert_eq!(setup[..13], [1, 1, 0x60, 0, 0, 0, 0x90, 0, 0, 0, 0, 0, 0x7b]);
        assert_eq!(setup[22], 3);
        assert_eq!(stored(VideoCodec::Hevc, &key), [0, 0, 0, 3, 0x26, 1, 8]);
        // Temporal delimiter, then a sequence header: profile 0, level 9 (4.1), main tier.
        let sequence = [0x0A, 5, 0x00, 0x00, 0x00, 0x48, 0x01];
        let unit = [&[0x12, 0][..], &sequence, &[0x32, 1, 0x10]].concat();
        let setup = decoder_setup(VideoCodec::Av1, &unit).unwrap();
        assert_eq!(setup[..4], [0x81, 9, 0b1100, 0]);
        assert_eq!(setup[4..], sequence);
        assert_eq!(stored(VideoCodec::Av1, &unit), [&sequence[..], &[0x32, 1, 0x10]].concat());
        // Nothing cut short may panic.
        for end in 0..key.len() {
            for codec in [VideoCodec::Hevc, VideoCodec::Av1, VideoCodec::H264] {
                let _ = (decoder_setup(codec, &key[..end]), stored(codec, &key[..end]));
            }
        }
    }
}

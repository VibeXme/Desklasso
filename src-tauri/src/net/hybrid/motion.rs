use bytes::{BufMut, Bytes, BytesMut};

use crate::protocol::{InputEvent, InputPacket};

const RELATIVE_SIZE: usize = 26;

/// Everything moved since the connection began, wrapping. It ends every packet, so the next one to
/// arrive makes up for all that were lost before it, however many.
type Total = (i32, i32);
const TOTAL_SIZE: usize = 8;

#[derive(Default)]
pub(crate) struct History {
    previous: Option<InputPacket>,
    total: Total,
}

/// What the host has applied so far.
#[derive(Default)]
pub(crate) struct Received {
    seq: Option<u64>,
    total: Option<Total>,
}

impl History {
    pub(crate) fn encode(&mut self, packet: InputPacket) -> Bytes {
        let current = packet.encode();
        let InputEvent::MouseMoveRel { dx, dy } = packet.event else {
            return current;
        };
        self.total = (self.total.0.wrapping_add(dx), self.total.1.wrapping_add(dy));
        // Hosts up to 7.15 read whole earlier moves here and ignore the total after them.
        let mut bytes = BytesMut::with_capacity(2 * RELATIVE_SIZE + TOTAL_SIZE);
        bytes.extend_from_slice(&current);
        if let Some(previous) = self.previous.replace(packet) {
            bytes.extend_from_slice(&previous.encode());
        }
        bytes.put_i32(self.total.0);
        bytes.put_i32(self.total.1);
        bytes.freeze()
    }
}

pub(crate) fn relative(packet: &InputPacket) -> bool {
    matches!(packet.event, InputEvent::MouseMoveRel { .. })
}

fn total(bytes: &[u8]) -> Option<Total> {
    let [a, b, c, d, e, f, g, h] = *bytes else { return None };
    Some((i32::from_be_bytes([a, b, c, d]), i32::from_be_bytes([e, f, g, h])))
}

pub(crate) fn receive(bytes: &[u8], last: &mut Received, mut emit: impl FnMut(InputPacket)) {
    let Ok(current) = InputPacket::decode(bytes) else {
        return;
    };
    if !relative(&current) {
        emit(current);
        return;
    }
    if last.seq.is_some_and(|seq| seq >= current.seq) {
        return;
    }
    let history = bytes.get(RELATIVE_SIZE..).filter(|tail| tail.len() <= 2 * RELATIVE_SIZE).unwrap_or_default();
    let moves = history.chunks_exact(RELATIVE_SIZE);
    let now = total(moves.remainder());
    if let (Some(now), Some(before)) = (now, last.total) {
        let event = InputEvent::MouseMoveRel { dx: now.0.wrapping_sub(before.0), dy: now.1.wrapping_sub(before.1) };
        emit(InputPacket { event, ..current });
    } else {
        // The first move, or a viewer up to 7.15: whole earlier moves instead of a total.
        for bytes in moves {
            if let Ok(previous) = InputPacket::decode(bytes)
                && relative(&previous)
                && previous.seq < current.seq
                && last.seq.is_none_or(|seq| seq < previous.seq)
            {
                last.seq = Some(previous.seq);
                emit(previous);
            }
        }
        emit(current);
    }
    *last = Received { seq: Some(current.seq), total: now };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(seq: u64) -> InputPacket {
        InputPacket { seq, client_ts_us: 0, event: InputEvent::MouseMoveRel { dx: 1, dy: -1 } }
    }

    /// Adds up what the host's mouse does with these packets.
    fn moved<'a>(packets: impl IntoIterator<Item = &'a Bytes>) -> (i32, i32) {
        let (mut last, mut sum) = (Received::default(), (0, 0));
        for bytes in packets {
            receive(bytes, &mut last, |packet| {
                if let InputEvent::MouseMoveRel { dx, dy } = packet.event {
                    sum = (sum.0 + dx, sum.1 + dy);
                }
            });
        }
        sum
    }

    #[test]
    fn a_long_gap_loses_no_motion() {
        let mut history = History { total: (i32::MAX - 5, i32::MIN + 5), ..Default::default() };
        let sent: Vec<_> = (1..=100).map(|seq| history.encode(step(seq))).collect();
        assert_eq!(InputPacket::decode(&sent[99]).unwrap(), step(100));
        assert_eq!(moved(&sent), (100, -100));
        // 50 in a row lost, then a late and a repeated one.
        assert_eq!(moved(sent[..20].iter().chain(&sent[70..]).chain([&sent[40], &sent[99]])), (100, -100));
    }

    #[test]
    fn older_viewers_and_hosts_still_understand_each_other() {
        // A 7.15 viewer sends up to two earlier moves and no total.
        let old = |seqs: &[u64]| Bytes::from(seqs.iter().flat_map(|seq| step(*seq).encode()).collect::<Vec<u8>>());
        assert_eq!(moved(&[old(&[1]), old(&[4, 2, 3]), old(&[4, 2, 3])]), (4, -4));
        // A 7.15 host reads whole moves after the first and drops tails longer than two.
        let mut history = History::default();
        history.encode(step(1));
        let bytes = history.encode(step(2));
        let tail = &bytes[RELATIVE_SIZE..];
        assert!(tail.len() <= 2 * RELATIVE_SIZE);
        assert_eq!(tail.chunks_exact(RELATIVE_SIZE).map(|one| InputPacket::decode(one).unwrap()).collect::<Vec<_>>(), [step(1)]);
    }
}

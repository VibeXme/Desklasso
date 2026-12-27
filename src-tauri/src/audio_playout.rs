//! Plays received sound on time: puts packets in order, fills in what is missing, and keeps just
//! as much waiting as the network's unevenness needs. Lives on the output device's own thread.
use super::*;
use opus1::{Channels, OpusDecoder, SampleRate};
use std::time::{Duration, Instant};

const RATE: usize = RNNOISE_SAMPLE_RATE as usize;
/// Even a perfect network's packets and the sound card's requests never line up exactly.
const LEAST_WAIT_MS: usize = 10;
/// Beyond this, sound falls behind the picture more than a rare gap would hurt.
const MOST_WAIT_MS: usize = 100;
/// Lost in a row and still filled in; anything longer continues with what came next.
const MOST_FILLED: u32 = 5;
const BLEND_MS: usize = 5;
/// Repeated or left out in one go: a whole wave, down to 50 Hz.
const WAVE_MS: std::ops::Range<usize> = 3..20;
/// Already played, kept to continue from.
const HISTORY_MS: usize = 30;

/// How late packets are, beside the fastest ones of the last seconds.
#[derive(Default)]
struct Lateness {
    start: Option<Instant>,
    /// The last packet and when its sound was taken.
    clock: Option<(u32, i64)>,
    /// Least and most delay in each of the last seconds.
    seconds: VecDeque<(u64, i64, i64)>,
}

impl Lateness {
    fn note(&mut self, header: &AudioPacketHeader, length_us: i64, at: Instant) {
        let since = at.duration_since(*self.start.get_or_insert(at));
        let stamp = header.timestamp_us as i64;
        let steps = self.clock.map_or(1, |(seq, _)| header.seq.wrapping_sub(seq) as i32);
        let taken = self.clock.map_or(stamp, |(_, taken)| {
            // The count of packets also shows a host that hands its sound over unevenly.
            let next = taken.saturating_add(i64::from(steps) * length_us);
            let off = stamp.saturating_sub(next);
            // Further apart, there was a pause.
            if off.abs() > 100_000 { stamp } else { next + off / 1_000 }
        });
        self.clock = Some((header.seq, taken));
        let delay = (since.as_micros() as i64).saturating_sub(taken);
        // What replaces a lost Opus frame comes with this packet, so it is later by that much.
        let missing = steps.saturating_sub(1);
        let made_up = header.codec == AudioCodec::Opus as u8 && (1..=MOST_FILLED as i32).contains(&missing);
        let latest = if made_up { delay.saturating_add(length_us) } else { delay };
        let second = since.as_secs();
        match self.seconds.back_mut() {
            Some((last, least, most)) if *last == second => {
                *least = (*least).min(delay);
                *most = (*most).max(latest);
            }
            _ => self.seconds.push_back((second, delay, latest)),
        }
        while self.seconds.front().is_some_and(|(first, ..)| first + 20 <= second) {
            self.seconds.pop_front();
        }
    }

    /// What nearly all packets stay under. A single bad second does not count: one gap costs
    /// less than twenty seconds of delay.
    fn usual(&self) -> Duration {
        let least = self.seconds.iter().map(|(_, least, _)| *least).min().unwrap_or(0);
        let (mut most, mut second) = (0, if self.seconds.len() > 1 { Some(0) } else { None });
        for (.., late) in &self.seconds {
            let late = late.saturating_sub(least);
            if late > most {
                second = second.map(|_| most);
                most = late;
            } else {
                second = second.map(|second| second.max(late));
            }
        }
        Duration::from_micros(second.unwrap_or(most) as u64)
    }
}

struct Spare {
    block: Vec<f32>,
    pcm: Vec<f32>,
    remixed: Vec<f32>,
    next: Vec<f32>,
    made: Vec<f32>,
    mono: Vec<f32>,
}

pub(super) struct Playout {
    rate: usize,
    channels: usize,
    decoder: Option<OpusDecoder>,
    resampler: CubicResampler,
    lateness: Lateness,
    /// Arrived and not decoded yet, with their length in frames at 48 kHz.
    pending: Vec<(AudioPacket, usize)>,
    last_seq: Option<u32>,
    /// Interleaved: `played` frames of history, then what comes next.
    samples: VecDeque<f32>,
    played: usize,
    /// Nothing real is left, so the last wave repeats and fades until enough has arrived.
    dry: bool,
    /// That wave, and how much of it has been repeated.
    wave: Vec<f32>,
    repeated: Option<usize>,
    /// Waits this many frames more after short gaps: a busy device asks for sound unevenly.
    extra: f32,
    /// The most that waited since the last look, and the frames played since.
    peak: usize,
    since: usize,
    pub(super) arrivals: Arc<Arrivals>,
    /// Memory that is used again, so that the sound card's thread never waits for more.
    spare: Spare,
    /// Only for sound that steps back for a voice.
    pub(super) duck: Option<crate::voice_dsp::Ducker>,
}

impl Playout {
    pub(super) fn new(rate: u32, channels: u16) -> Self {
        // Room for the longest gap that is filled in, so that growing is over before the first one.
        let room = || Vec::with_capacity((rate as usize).max(RATE) / 2);
        Self {
            rate: (rate as usize).max(8_000),
            channels: usize::from(channels).max(1),
            decoder: OpusDecoder::new(SampleRate::Hz48000, Channels::Stereo).ok(),
            resampler: CubicResampler::default(),
            lateness: Lateness::default(),
            pending: Vec::with_capacity(32),
            last_seq: None,
            samples: VecDeque::with_capacity(32_768),
            played: 0,
            dry: true,
            wave: room(),
            repeated: None,
            extra: 0.0,
            peak: 0,
            since: 0,
            arrivals: Arc::default(),
            spare: Spare { block: room(), pcm: room(), remixed: room(), next: room(), made: room(), mono: room() },
            duck: None,
        }
    }

    fn frames(&self, ms: usize) -> usize {
        self.rate * ms / 1_000
    }

    fn queued(&self) -> usize {
        (self.samples.len() / self.channels).saturating_sub(self.played)
    }

    /// Everything that is here, decoded or not.
    fn level(&self) -> usize {
        self.queued() + self.pending.iter().map(|(_, frames)| frames).sum::<usize>() * self.rate / RATE
    }

    pub(super) fn push(&mut self, packet: AudioPacket, at: Instant) {
        let header = packet.header;
        let channels = usize::from(header.channels);
        if !matches!(channels, 1 | 2) {
            return;
        }
        let frames = match header.codec {
            codec if codec == AudioCodec::Opus as u8 => {
                self.decoder.as_ref().and_then(|decoder| decoder.nb_samples(&packet.payload).ok()).unwrap_or(0)
            }
            codec if codec == AudioCodec::PcmI16 as u8 => packet.payload.len() / 2 / channels,
            codec if codec == AudioCodec::PcmF32 as u8 => packet.payload.len() / 4 / channels,
            _ => 0,
        };
        if frames == 0 || frames > RATE / 5 {
            return;
        }
        if let Some(last) = self.last_seq {
            let distance = header.seq.wrapping_sub(last) as i32;
            if distance < -1_000 {
                // Far too old to be late: the host counts from the start again.
                self.last_seq = None;
                self.pending.clear();
                self.lateness = Lateness::default();
            } else if distance <= 0 {
                return;
            }
        }
        if self.pending.len() >= 200 || self.pending.iter().any(|(packet, _)| packet.header.seq == header.seq) {
            return;
        }
        if header.flags & audio_flags::LEAD_IN == 0 {
            self.lateness.note(&header, (frames * 1_000_000 / RATE) as i64, at);
        }
        self.pending.push((packet, frames));
    }

    /// Fills `out` with what is due.
    pub(super) fn render<T: cpal::Sample + cpal::FromSample<f32>>(&mut self, out: &mut [T], volume: f32) {
        let need = out.len() / self.channels;
        let usual = self.frames(1) * self.lateness.usual().as_micros() as usize / 1_000;
        self.extra *= 1.0 - (need as f32 / self.frames(60_000) as f32).min(1.0);
        let wait = (usual + self.extra as usize + self.frames(BLEND_MS)).clamp(self.frames(LEAST_WAIT_MS), self.frames(MOST_WAIT_MS));
        self.take_pending(need, need + wait);
        self.keep_pace(need, need + wait);
        let missing = need.saturating_sub(self.queued());
        if missing > 0 {
            self.dry = true;
            self.continue_sound(missing);
            self.samples.extend(&self.spare.made);
        }
        let start = self.played * self.channels;
        let mut power = 0.0;
        self.arrivals.jitter_us.store(self.lateness.usual().as_micros() as u32, Ordering::Relaxed);
        let target = crate::voice_dsp::duck_target();
        let mut loudness = volume;
        for (index, (slot, sample)) in out.iter_mut().zip(self.samples.range(start.min(self.samples.len())..)).enumerate() {
            if index % self.channels == 0 && let Some(duck) = &mut self.duck {
                loudness = volume * duck.next(target);
            }
            let sample = (sample * loudness).clamp(-1.0, 1.0);
            power += sample * sample;
            *slot = T::from_sample(sample);
        }
        note_level(&PLAYED, power, out.len());
        self.played += need;
        let old = self.played.saturating_sub(self.frames(HISTORY_MS));
        self.samples.drain(..(old * self.channels).min(self.samples.len()));
        self.played -= old;
    }

    /// Decodes what can play now. A missing packet is waited for until its sound is due.
    fn take_pending(&mut self, need: usize, wanted: usize) {
        if self.dry && self.level() < wanted {
            return;
        }
        while let Some(index) = {
            let first = self.last_seq.or(self.pending.first().map(|(packet, _)| packet.header.seq)).unwrap_or(0);
            (0..self.pending.len()).min_by_key(|&index| self.pending[index].0.header.seq.wrapping_sub(first) as i32)
        } {
            let seq = self.pending[index].0.header.seq;
            let lost = self.last_seq.map_or(0, |last| seq.wrapping_sub(last).wrapping_sub(1));
            if lost > 0 && !self.dry && self.queued() >= need + self.frames(BLEND_MS) {
                return;
            }
            let (packet, frames) = self.pending.swap_remove(index);
            self.arrivals.played.fetch_add(1, Ordering::Relaxed);
            self.arrivals.lost.fetch_add(lost.min(50), Ordering::Relaxed);
            let skipped = lost > MOST_FILLED;
            self.append(&packet, frames, if skipped { 0 } else { lost }, skipped);
            self.last_seq = Some(seq);
        }
    }

    fn append(&mut self, packet: &AudioPacket, frames: usize, lost: u32, skipped: bool) {
        // Longer, it was a pause and not a gap.
        if self.dry && self.repeated.is_some_and(|played| played < self.frames(200)) {
            self.extra = (self.extra + self.frames(5) as f32).min(self.frames(30) as f32);
        }
        let bytes = &packet.payload;
        let sent = usize::from(packet.header.channels);
        // Sound that broke off, or skips too much to fill in, goes over softly.
        let filled = std::mem::take(&mut self.dry);
        let mut blend = filled || skipped;
        let mut pcm = std::mem::take(&mut self.spare.pcm);
        pcm.clear();
        let sent = if packet.header.codec == AudioCodec::Opus as u8 {
            let Some(decoder) = self.decoder.as_mut() else { return };
            let block = &mut self.spare.block;
            block.clear();
            block.resize(frames * 2, 0.0);
            for left in (0..lost).rev() {
                // Voices carry a rough copy of the packet before.
                let made = if left == 0 { decoder.decode_fec(bytes, frames, block) } else { decoder.decode(&[], frames, block) };
                // Repeating has filled the gap already; the decoder still has to go through it, or
                // what follows starts out far too quiet.
                if !filled {
                    pcm.extend_from_slice(&block[..made.unwrap_or(0).min(frames) * 2]);
                }
            }
            let made = decoder.decode(bytes, frames, block).or_else(|_| decoder.decode(&[], frames, block));
            pcm.extend_from_slice(&block[..made.unwrap_or(0).min(frames) * 2]);
            2
        } else {
            if lost > 0 && !filled {
                self.continue_sound(lost as usize * frames * self.rate / RATE);
                self.samples.extend(&self.spare.made);
                blend = true;
            }
            if packet.header.codec == AudioCodec::PcmF32 as u8 {
                pcm.extend(samples_f32(bytes));
            } else {
                pcm.extend(samples_i16(bytes));
            }
            sent
        };
        remix_channels(&pcm, sent, self.channels, &mut self.spare.remixed);
        self.spare.pcm = pcm;
        self.resampler.process(&self.spare.remixed, RNNOISE_SAMPLE_RATE, self.rate as u32, self.channels, &mut self.spare.next);
        if blend {
            self.continue_sound(self.frames(BLEND_MS).min(self.spare.next.len() / self.channels));
            crossfade(&self.spare.made, &mut self.spare.next, self.channels);
        }
        self.samples.extend(&self.spare.next);
        self.repeated = None;
    }

    /// Puts the sound's last wave in `spare.made`, again and again and fading: what a short gap
    /// sounds least wrong with.
    fn continue_sound(&mut self, frames: usize) {
        let from = self.repeated.unwrap_or_else(|| {
            self.find_last_wave();
            0
        });
        let (slowly, channels, wave) = (self.frames(40) as f32, self.channels, &self.wave);
        self.spare.made.clear();
        self.spare.made.extend(
            (from * channels..(from + frames) * channels)
                .map(|at| wave[at % wave.len()] * (-((at / channels) as f32) / slowly).exp()),
        );
        self.repeated = Some(from + frames);
    }

    fn find_last_wave(&mut self) {
        let longest = self.frames(WAVE_MS.end + BLEND_MS);
        self.wave.clear();
        let Some(end) = self.samples.len().checked_sub(longest * self.channels) else {
            self.wave.resize(self.channels, 0.0);
            return;
        };
        let mut tail = std::mem::take(&mut self.spare.mono);
        tail.clear();
        tail.extend((0..longest).rev().map(|frame| self.loudness(end + frame * self.channels)));
        let (wave, _) = self.best_wave(&tail);
        self.spare.mono = tail;
        self.wave.extend(self.samples.range(self.samples.len() - wave * self.channels..));
    }

    /// Left and right together at one place in `samples`.
    fn loudness(&self, at: usize) -> f32 {
        self.samples[at] + if self.channels > 1 { self.samples[at + 1] } else { 0.0 }
    }

    /// The step after which `sound` looks most like its beginning, and how much (1 is the same).
    fn best_wave(&self, sound: &[f32]) -> (usize, f32) {
        let width = self.frames(BLEND_MS);
        let head = &sound[..width];
        let mut best = (self.frames(WAVE_MS.start), -1.0);
        for step in self.frames(WAVE_MS.start)..=self.frames(WAVE_MS.end) {
            let (mut both, mut one, mut two) = (0.0f32, 1e-9f32, 1e-9f32);
            for (a, b) in head.iter().zip(&sound[step..]).step_by(2) {
                both += a * b;
                one += a * a;
                two += b * b;
            }
            let alike = (both + 1e-9) / (one * two).sqrt();
            if alike > best.1 {
                best = (step, alike);
            }
        }
        best
    }

    /// Leaves out or repeats a whole wave when too much or too little waits. That can hardly be
    /// heard, unlike a jump, and the pitch stays the same.
    fn keep_pace(&mut self, need: usize, wanted: usize) {
        let level = self.level();
        self.peak = self.peak.max(level);
        self.since += need;
        let urgent = level > wanted + self.frames(30);
        if self.dry || self.since < self.frames(if urgent { 30 } else { 100 }) {
            return;
        }
        let peak = std::mem::take(&mut self.peak);
        self.since = 0;
        let longer = peak + self.frames(5) < wanted;
        if !longer && peak <= wanted + self.frames(10) {
            return;
        }
        let (channels, width) = (self.channels, self.frames(BLEND_MS));
        let longest = self.frames(WAVE_MS.end) + width;
        if self.queued() < longest {
            return;
        }
        let start = self.played * channels;
        let mut head = std::mem::take(&mut self.spare.mono);
        head.clear();
        head.extend((0..longest).map(|frame| self.loudness(start + frame * channels)));
        let (mut wave, alike) = self.best_wave(&head);
        self.spare.mono = head;
        if alike < 0.5 && !urgent {
            return;
        }
        // Seconds behind, for example after the device slept.
        if level > wanted + self.frames(150) {
            wave = (level - wanted).min(self.queued() - width);
        }
        let next = &mut self.spare.next;
        next.clear();
        next.extend(self.samples.drain(start..));
        let (step, blend) = (wave * channels, width * channels);
        if longer {
            self.samples.extend(&next[..step]);
        }
        for at in 0..blend {
            let share = (at / channels) as f32 / width as f32;
            let (now, later) = (next[at], next[at + step]);
            next[at] = if longer { later + (now - later) * share } else { now + (later - now) * share };
        }
        self.samples.extend(&next[..blend]);
        self.samples.extend(&next[if longer { blend } else { step + blend }..]);
    }
}

/// Goes over from `from` to `to`, in place.
fn crossfade(from: &[f32], to: &mut [f32], channels: usize) {
    let length = from.len() as f32;
    for (index, (a, b)) in from.iter().zip(to.iter_mut()).enumerate() {
        let share = (index / channels * channels) as f32 / length;
        *b = a + (*b - a) * share;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::hybrid::sound::{Compressor, Copies, Unpacker};

    /// A network: usual jitter, share lost, every how many ms it stops, for how long, how much
    /// faster the host's sound card runs, and how late the viewer's own asks for sound.
    struct Network(f64, f64, f64, f64, f64, f64);
    const CALM: Network = Network(1.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    const BUSY: Network = Network(1.0, 0.0, 0.0, 0.0, 0.0, 15.0);
    const DRIFT: Network = Network(1.0, 0.0, 0.0, 0.0, -200e-6, 0.0);
    const WIFI: Network = Network(4.0, 0.01, 2_000.0, 50.0, 0.0, 0.0);
    const LOSSY: Network = Network(3.0, 0.05, 0.0, 0.0, 0.0, 0.0);
    const STALLS: Network = Network(3.0, 0.0, 5_000.0, 150.0, 0.0, 0.0);

    fn random(seed: &mut u64) -> f64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Plays half a minute of a tone over `network`, after ten seconds to settle: clicks, 10 ms blocks
    /// that do not sound right, and the average wait in ms.
    fn play(network: &Network, opus: bool, rate: u32, callback: usize) -> (usize, usize, f64) {
        let &Network(jitter, loss, every, stop, drift, busy) = network;
        let mut seed = 0x9E37_79B9_7F4A_7C15;
        let (mut compressor, mut copies) = (Compressor::default(), Copies::default());
        let (mut arrivals, mut free) = (Vec::new(), 0.0f64);
        for n in 0..8_000u32 {
            let sent = f64::from(n / 2 + 1) * 10.0 * (1.0 + drift);
            let samples: Vec<f32> = (0..240u32)
                .flat_map(|i| [0.5 * (std::f32::consts::TAU * 300.0 * ((n % 1_000) * 240 + i) as f32 / 48_000.0).sin(); 2])
                .collect();
            let header = AudioPacketHeader { codec: AudioCodec::PcmI16 as u8, flags: 0, channels: 2, seq: n, timestamp_us: 9_000_000_000 + (sent * 1_000.0) as u64 };
            let mut packet = AudioPacket { header, payload: f32_slice_to_i16_bytes(&samples) };
            if opus {
                let Some(small) = compressor.add(&packet, 128) else { continue };
                packet = copies.pack(small);
            }
            let mut at = sent - jitter * (1.0 - random(&mut seed)).ln();
            if every > 0.0 && sent % every < stop {
                at = at.max(sent - sent % every + stop);
            }
            free = free.max(at); // Wi-Fi keeps the order.
            if random(&mut seed) >= loss {
                arrivals.push((free, packet));
            }
        }
        let mut playout = Playout::new(rate, 2);
        let mut unpacker = Unpacker::default();
        let start = Instant::now();
        let mut arrivals = arrivals.into_iter().peekable();
        let (mut out, mut waited, mut now, mut blocks) = (Vec::new(), 0.0, 5.0, 0);
        let mut block = vec![0f32; callback * 2];
        while now < 40_000.0 {
            let asked = now + busy * random(&mut seed).powi(3);
            while let Some((at, packet)) = arrivals.next_if(|(at, _)| *at <= asked) {
                for packet in unpacker.unpack(packet) {
                    playout.push(packet, start + Duration::from_secs_f64(at / 1_000.0));
                }
            }
            playout.render(&mut block, 1.0);
            if now > 10_000.0 {
                out.extend(block.iter().step_by(2));
                waited += playout.level() as f64 * 1_000.0 / f64::from(rate);
                blocks += 1;
            }
            now += callback as f64 * 1_000.0 / f64::from(rate);
        }
        let clicks = out.windows(2).filter(|pair: &&[f32]| (pair[1] - pair[0]).abs() > 0.06).count();
        let wrong = out.chunks_exact(rate as usize / 100).filter(|block| {
            let loud = (block.iter().map(|s| s * s).sum::<f32>() / block.len() as f32).sqrt();
            !(0.28..0.43).contains(&loud)
        });
        (clicks, wrong.count(), waited / f64::from(blocks))
    }

    /// Counts what one thread asks memory for.
    struct Counting;
    thread_local!(static ASKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });
    #[global_allocator]
    static COUNTING: Counting = Counting;
    // SAFETY: everything goes to the system's own allocator unchanged.
    unsafe impl std::alloc::GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
            let _ = ASKED.try_with(|asked| asked.set(asked.get() + 1));
            unsafe { std::alloc::System.alloc(layout) }
        }
        unsafe fn dealloc(&self, at: *mut u8, layout: std::alloc::Layout) {
            unsafe { std::alloc::System.dealloc(at, layout) }
        }
        unsafe fn realloc(&self, at: *mut u8, layout: std::alloc::Layout, size: usize) -> *mut u8 {
            let _ = ASKED.try_with(|asked| asked.set(asked.get() + 1));
            unsafe { std::alloc::System.realloc(at, layout, size) }
        }
    }

    /// The sound card's thread may not wait for memory, however bad the network is.
    #[test]
    fn playing_asks_for_no_memory_once_it_runs() {
        for (codec, rate) in [(AudioCodec::PcmI16, 48_000), (AudioCodec::PcmF32, 44_100), (AudioCodec::Opus, 48_000), (AudioCodec::Opus, 44_100)] {
            let (mut playout, mut compressor, start) = (Playout::new(rate, 2), Compressor::default(), Instant::now());
            let (mut block, mut asked, mut seed) = (vec![0f32; rate as usize / 100 * 2], 0, 77);
            for tick in 0..3_000u32 {
                for seq in [tick * 2, tick * 2 + 1] {
                    let samples: Vec<f32> = (0..480).map(|i| (i as f32 / 19.0).sin() * 0.3).collect();
                    let header = AudioPacketHeader { codec: AudioCodec::PcmI16 as u8, flags: 0, channels: 2, seq, timestamp_us: u64::from(seq) * 5_000 };
                    let mut packet = AudioPacket { header, payload: f32_slice_to_i16_bytes(&samples) };
                    if codec == AudioCodec::PcmF32 {
                        packet.header.codec = codec as u8;
                        packet.payload = samples.iter().flat_map(|sample| sample.to_le_bytes()).collect::<Vec<u8>>().into();
                    } else if codec == AudioCodec::Opus {
                        let Some(small) = compressor.add(&packet, 128) else { continue };
                        packet = small;
                    }
                    // Every now and then a packet is lost, and every five seconds nothing comes for a while.
                    if random(&mut seed) > 0.05 && tick % 500 > 15 {
                        playout.push(packet, start + Duration::from_millis(u64::from(tick) * 10));
                    }
                }
                let before = ASKED.get();
                playout.render(&mut block, 1.0);
                if tick > 1_000 {
                    asked += ASKED.get() - before;
                }
            }
            println!("{codec:?} at {rate} Hz: {asked} times in 20 s");
            assert_eq!(asked, 0, "{codec:?} at {rate} Hz");
        }
    }

    #[test]
    fn sound_stays_whole_on_bad_networks() {
        // Before, with old hosts in a whole minute: 274 clicks and 22 wrong blocks on "wifi", 1569 and
        // 56 on "lossy", 0 and 90 on "stalls".
        for (name, network, opus, wrong, wait) in [
            ("calm", CALM, true, 0, 20.0),
            ("calm, old host", CALM, false, 0, 20.0),
            ("drift", DRIFT, true, 0, 20.0),
            ("busy viewer", BUSY, true, 3, 30.0),
            ("wifi", WIFI, true, 2, 70.0),
            ("wifi, old host", WIFI, false, 10, 70.0),
            ("lossy", LOSSY, true, 2, 50.0),
            ("lossy, old host", LOSSY, false, 30, 50.0),
            ("stalls", STALLS, true, 40, 110.0),
        ] {
            let got = play(&network, opus, 48_000, 480);
            println!("{name:16} clicks {:4}  wrong {:3}  waits {:.1} ms", got.0, got.1, got.2);
            assert!(got.0 == 0 && got.1 <= wrong && got.2 <= wait, "{name}: {got:?}");
        }
    }

    #[test]
    fn other_sound_cards_play_it_as_well() {
        for (rate, callback) in [(44_100, 441), (48_000, 96), (48_000, 1_024), (96_000, 960)] {
            let got = play(&WIFI, true, rate, callback);
            println!("{rate} Hz by {callback}: {got:?}");
            assert!(got.0 == 0 && got.1 <= 4, "{rate} Hz by {callback}: {got:?}");
        }
    }

    #[test]
    fn a_voice_survives_lost_packets() {
        use opus1::{Application, InbandFec, OpusEncoder};
        let mut encoder = OpusEncoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip).unwrap();
        encoder.set_bitrate(opus1::Bitrate::BitsPerSecond(std::num::NonZeroU32::new(32_000).unwrap()));
        encoder.set_inband_fec(InbandFec::On);
        encoder.set_packet_loss_perc(10).unwrap();
        let (mut playout, start) = (Playout::new(48_000, 2), Instant::now());
        let (mut out, mut block, mut packet) = (Vec::new(), [0f32; 960], [0; 1_000]);
        for tick in 0..1_000u32 {
            if tick % 2 == 0 {
                let seq = tick / 2;
                // Like a sung vowel: the codec treats plain tones as music, which it can't back up.
                let tone: Vec<f32> = (0..960).map(|i| (1..25).map(|n| {
                    let hz = 140.0 * n as f32;
                    let shape = |at: f32, width: f32| 1.0 / (1.0 + ((hz - at) / width).powi(2));
                    0.12 * (shape(500.0, 200.0) + 0.5 * shape(1_500.0, 250.0)) * (std::f32::consts::TAU * hz * ((seq * 960 + i) % 48_000) as f32 / 48_000.0).sin()
                }).sum()).collect();
                let size = encoder.encode(&tone, 960, &mut packet).unwrap();
                if seq % 9 != 8 {
                    let header = AudioPacketHeader { codec: AudioCodec::Opus as u8, flags: 0, channels: 1, seq, timestamp_us: u64::from(seq) * 20_000 };
                    playout.push(AudioPacket { header, payload: Bytes::copy_from_slice(&packet[..size]) }, start + Duration::from_millis(u64::from(tick) * 10));
                }
            }
            playout.render(&mut block, 1.0);
            out.extend(block.iter().step_by(2).copied());
        }
        let out = &out[96_000..];
        let clicks = out.windows(2).filter(|pair: &&[f32]| (pair[1] - pair[0]).abs() > 0.25).count();
        // Usually 0.13, and at least 0.066 on Windows. Linux works the codec's numbers out slightly
        // differently. Without the backup copies the quietest blocks are at 0.001.
        let quietest = out.chunks_exact(480).map(|block| (block.iter().map(|s| s * s).sum::<f32>() / 480.0).sqrt()).fold(f32::MAX, f32::min);
        assert!(clicks == 0 && quietest > 0.04, "{clicks} clicks, quietest block {quietest}");
    }

    /// Far too quiet to hear, through this PC's own output (`--ignored`).
    #[test]
    #[ignore = "needs a sound card"]
    fn a_real_sound_card_plays_without_a_gap() {
        let playback = start_client_audio_playback().unwrap();
        playback.set_volume(0.000_1);
        let mut compressor = Compressor::default();
        let (start, mut steady, mut least) = (Instant::now(), 0, f32::MAX);
        for n in 0..2_000u32 {
            let samples: Vec<f32> = (0..240).flat_map(|i| [0.5 * (std::f32::consts::TAU * 300.0 * (n % 1_000 * 240 + i) as f32 / 48_000.0).sin(); 2]).collect();
            let header = AudioPacketHeader { codec: AudioCodec::PcmI16 as u8, flags: 0, channels: 2, seq: n, timestamp_us: now_unix_us() };
            if let Some(small) = compressor.add(&AudioPacket { header, payload: f32_slice_to_i16_bytes(&samples) }, 128) {
                playback.push_packet(&small);
            }
            std::thread::sleep((start + Duration::from_millis(5) * n).saturating_duration_since(Instant::now()));
            if n % 10 == 0 && n > 200 {
                least = least.min(take_levels().0);
                steady += 1;
            }
        }
        println!("least level {least} in {steady} looks");
        playback.stop();
        assert!(least > 0.000_03, "a gap: {least}");
    }

    #[test]
    fn a_pause_adds_no_delay_and_nonsense_is_ignored() {
        let start = Instant::now();
        let mut playout = Playout::new(48_000, 6);
        let mut out = [0i16; 480 * 6];
        playout.render(&mut out, 1.0);
        assert!(out.iter().all(|sample| *sample == 0), "silent before anything came");
        let mut seq = 0;
        for tick in 0..3_000u64 {
            // Two seconds of sound, then one without a packet.
            if tick % 300 < 200 {
                seq += 1;
                let header = AudioPacketHeader { codec: AudioCodec::PcmI16 as u8, flags: 0, channels: 1, seq, timestamp_us: tick * 10_000 };
                playout.push(AudioPacket { header, payload: f32_slice_to_i16_bytes(&[0.25; 480]) }, start + Duration::from_millis(tick * 10));
            }
            playout.render(&mut out, 1.0);
        }
        assert!(playout.lateness.usual() < Duration::from_millis(3), "{:?}", playout.lateness.usual());
        for (codec, channels, size) in [(9, 2, 960), (1, 2, 3), (1, 0, 40), (3, 2, 1), (3, 9, 960), (3, 1, 60_000)] {
            seq += 1;
            let header = AudioPacketHeader { codec, flags: 0, channels, seq, timestamp_us: u64::MAX };
            playout.push(AudioPacket { header, payload: Bytes::from(vec![0xff; size]) }, start);
            playout.render(&mut out, 1.0);
        }
    }
}

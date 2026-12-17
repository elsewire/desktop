//! The device owner can release both streams while a network tick is blocked.
use super::Gate;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, FromSample, SampleFormat, SizedSample, Stream, SupportedStreamConfig};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const RATE: u32 = 8000;
const FRAME: usize = 320;
const CAPACITY: usize = FRAME * 3;

struct Samples {
    queue: VecDeque<i16>,
    phase: u32,
    sum: i32,
    count: i32,
    mute_epoch: usize,
}

impl Default for Samples {
    fn default() -> Self {
        Self {
            queue: VecDeque::with_capacity(CAPACITY),
            phase: 0,
            sum: 0,
            count: 0,
            mute_epoch: 0,
        }
    }
}

impl Samples {
    fn push(&mut self, value: i16) {
        if self.queue.len() == CAPACITY {
            self.queue.pop_front();
        }
        self.queue.push_back(value);
    }

    fn clear(&mut self) {
        self.queue.clear();
        self.phase = 0;
        self.sum = 0;
        self.count = 0;
    }

    fn record<T: SizedSample>(&mut self, epoch: usize, input: &[T], channels: usize, rate: u32)
    where
        i16: FromSample<T>,
    {
        if self.mute_epoch != epoch {
            // The first device block after unmute can include audio sampled while muted.
            self.clear();
            self.mute_epoch = epoch;
        } else if epoch & 1 == 0 {
            self.capture(input, channels, rate);
        }
    }

    // Carry fractional time over device callbacks, including at 44.1 kHz.
    fn capture<T: SizedSample>(&mut self, input: &[T], channels: usize, rate: u32)
    where
        i16: FromSample<T>,
    {
        for frame in input.chunks_exact(channels) {
            self.sum += i32::from(frame[0].to_sample::<i16>());
            self.count += 1;
            self.phase += RATE;
            if self.phase >= rate {
                self.phase -= rate;
                self.push((self.sum / self.count) as i16);
                self.sum = 0;
                self.count = 0;
            }
        }
    }

    fn render<T: SizedSample + FromSample<i16>>(
        &mut self,
        output: &mut [T],
        channels: usize,
        rate: u32,
    ) {
        for frame in output.chunks_exact_mut(channels) {
            frame.fill(T::from_sample(
                self.queue.front().copied().unwrap_or_default(),
            ));
            self.phase += RATE;
            if self.phase >= rate {
                self.phase -= rate;
                self.queue.pop_front();
            }
        }
    }

    fn encode(&mut self) -> String {
        let mut bytes = [0; FRAME * 2];
        for pair in bytes.as_chunks_mut::<2>().0 {
            *pair = self.queue.pop_front().unwrap_or_default().to_le_bytes();
        }
        STANDARD.encode(bytes)
    }

    fn decode(&mut self, encoded: &str) -> Result<(), ()> {
        let mut bytes = [0; FRAME * 2];
        if STANDARD.decode_slice(encoded, &mut bytes).map_err(|_| ())? != bytes.len() {
            return Err(());
        }
        for pair in bytes.as_chunks::<2>().0 {
            self.push(i16::from_le_bytes(*pair));
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Buffers {
    input: Mutex<Samples>,
    output: Mutex<Samples>,
    failed: AtomicBool,
    finished: AtomicBool,
}

impl Buffers {
    pub fn start(gate: Arc<Gate>) -> Result<Arc<Self>, ()> {
        let buffers = Arc::new(Self::default());
        let owner = buffers.clone();
        std::thread::Builder::new()
            .name("voice-audio".into())
            .spawn(move || {
                if owner.run(gate).is_err() {
                    owner.failed.store(true, SeqCst);
                }
            })
            .map_err(|_| ())?;
        Ok(buffers)
    }

    pub fn stop(&self) {
        self.finished.store(true, SeqCst);
    }

    pub fn capture(&self, gate: &Gate) -> Result<String, ()> {
        if self.failed.load(SeqCst) {
            return Err(());
        }
        let mut input = self.input.lock().map_err(|_| ())?;
        let epoch = gate.mute_epoch.load(SeqCst);
        if epoch & 1 != 0 || input.mute_epoch != epoch {
            input.clear();
        }
        Ok(input.encode())
    }

    pub fn play(&self, data: &str) -> Result<(), ()> {
        self.output.lock().map_err(|_| ())?.decode(data)
    }

    fn active(&self, gate: &Gate) -> bool {
        !self.finished.load(SeqCst) && !self.failed.load(SeqCst) && gate.live()
    }

    fn run(self: &Arc<Self>, gate: Arc<Gate>) -> Result<(), ()> {
        let host = cpal::default_host();
        let speaker = host.default_output_device().ok_or(())?;
        let mic = host.default_input_device().ok_or(())?;
        let output = self.stream(
            &speaker,
            speaker.default_output_config().map_err(|_| ())?,
            gate.clone(),
            None,
        )?;
        if !self.active(&gate) {
            return Ok(());
        }
        output.play().map_err(|_| ())?;
        let mut input: Option<(usize, Stream)> = None;
        while self.active(&gate) {
            let epoch = gate.mute_epoch.load(SeqCst);
            // Dropping the stream releases the device and discards buffered mic data
            // even if the network worker is blocked during mute.
            if input.as_ref().is_some_and(|(active, _)| *active != epoch) {
                input = None;
            }
            if input.is_none() && epoch & 1 == 0 {
                let stream = self.stream(
                    &mic,
                    mic.default_input_config().map_err(|_| ())?,
                    gate.clone(),
                    Some(epoch),
                )?;
                if self.active(&gate) && gate.mute_epoch.load(SeqCst) == epoch {
                    stream.play().map_err(|_| ())?;
                    input = Some((epoch, stream));
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    fn stream(
        self: &Arc<Self>,
        device: &Device,
        config: SupportedStreamConfig,
        gate: Arc<Gate>,
        input_epoch: Option<usize>,
    ) -> Result<Stream, ()> {
        let rate = config.sample_rate().0;
        let channels = usize::from(config.channels());
        if channels == 0 || !(RATE..=768000).contains(&rate) {
            return Err(());
        }
        let buffers = self.clone();
        let errors = self.clone();
        let fail = move |_| errors.failed.store(true, SeqCst);
        // Audio callbacks must never wait for the network worker or allocate.
        macro_rules! build {
            ($sample:ty) => {{
                if let Some(epoch) = input_epoch {
                    device.build_input_stream(
                        &config.config(),
                        move |data: &[$sample], _| {
                            if let Ok(mut mic) = buffers.input.try_lock() {
                                if buffers.active(&gate) && gate.mute_epoch.load(SeqCst) == epoch {
                                    mic.record(epoch, data, channels, rate);
                                } else {
                                    mic.clear();
                                }
                            }
                        },
                        fail,
                        None,
                    )
                } else {
                    device.build_output_stream(
                        &config.config(),
                        move |data: &mut [$sample], _| {
                            if buffers.active(&gate)
                                && let Ok(mut speaker) = buffers.output.try_lock()
                            {
                                speaker.render(data, channels, rate);
                            } else {
                                data.fill(<$sample as cpal::Sample>::EQUILIBRIUM);
                            }
                        },
                        fail,
                        None,
                    )
                }
            }};
        }
        match config.sample_format() {
            SampleFormat::F32 => build!(f32),
            SampleFormat::I16 => build!(i16),
            SampleFormat::U16 => build!(u16),
            SampleFormat::I32 => build!(i32),
            _ => return Err(()),
        }
        .map_err(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::Call;

    #[test]
    fn stereo_capture_and_playback_preserve_fractional_time() {
        for rate in [8000, 44100, 48000, 96000] {
            let count = (rate / 25) as usize;
            let source = [-0.5_f32, 0.25].repeat(count);
            let mut mic = Samples::default();
            for chunk in source.chunks(74) {
                mic.capture(chunk, 2, rate);
            }
            assert_eq!(mic.queue.len(), FRAME);
            let mut speaker = Samples::default();
            speaker.decode(&mic.encode()).unwrap();
            let mut output = vec![0_i16; count * 2];
            for chunk in output.chunks_mut(42) {
                speaker.render(chunk, 2, rate);
            }
            assert!(output.iter().all(|&s| s == -16384));
            assert!(mic.queue.is_empty() && speaker.queue.is_empty());
        }
    }

    #[test]
    fn bounded_pcm_is_little_endian_and_pads_underruns() {
        let mut pcm = Samples::default();
        for n in 0..=CAPACITY {
            pcm.push(n as i16);
        }
        assert_eq!(pcm.queue.len(), CAPACITY);
        assert_eq!(pcm.queue.front(), Some(&1));
        assert!(pcm.decode("invalid").is_err());
        assert!(pcm.decode("AAAA").is_err());
        assert!(pcm.decode(&STANDARD.encode([0; FRAME * 2 + 1])).is_err());
        pcm.clear();
        pcm.push(-2);
        let bytes = STANDARD.decode(pcm.encode()).unwrap();
        assert_eq!(&bytes[..2], &[0xfe, 0xff]);
        assert_eq!(&bytes[2..], &[0; FRAME * 2 - 2]);
    }

    #[test]
    fn muting_discards_buffered_input_and_leaves_playback_alone() {
        let (call, worker) = Call::new(Default::default(), 1, i64::MAX, false);
        let buffers = Buffers::default();
        buffers.input.lock().unwrap().push(123);
        buffers.output.lock().unwrap().push(456);
        call.toggle_mute();
        let silence = STANDARD.encode([0; FRAME * 2]);
        assert_eq!(buffers.capture(&worker.gate).unwrap(), silence);
        call.toggle_mute();
        assert_eq!(buffers.capture(&worker.gate).unwrap(), silence);
        assert_eq!(buffers.output.lock().unwrap().queue.front(), Some(&456));
        drop(call);
        assert!(!buffers.active(&worker.gate));
    }

    #[test]
    fn fast_unmute_discards_queued_speech_and_the_straddling_device_block() {
        let (call, worker) = Call::new(Default::default(), 1, i64::MAX, false);
        let buffers = Buffers::default();
        let record = |sample| {
            let epoch = worker.gate.mute_epoch.load(SeqCst);
            buffers
                .input
                .lock()
                .unwrap()
                .record(epoch, &[sample; FRAME], 1, RATE);
        };
        let silence = STANDARD.encode([0; FRAME * 2]);
        record(123_i16);
        call.toggle_mute();
        call.toggle_mute();
        assert_eq!(buffers.capture(&worker.gate).unwrap(), silence);
        record(456);
        assert_eq!(buffers.capture(&worker.gate).unwrap(), silence);
        record(-1);
        assert_eq!(
            buffers.capture(&worker.gate).unwrap(),
            STANDARD.encode([255; FRAME * 2])
        );
        call.toggle_mute();
        record(789);
        record(789);
        assert!(buffers.input.lock().unwrap().queue.is_empty());
    }
}

// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! The computer's own audio output, through cpal: ALSA (and whatever sound
//! server sits behind it) on Linux, `CoreAudio` on macOS.

#[cfg(feature = "mister")]
pub(super) fn open() -> Box<dyn super::Output> {
    Box::new(crate::mister::audio::Queue::new())
}

#[cfg(any(feature = "desktop", feature = "kms"))]
pub(super) fn open() -> Box<dyn super::Output> {
    Box::new(native::Device::default())
}

#[cfg(any(feature = "desktop", feature = "kms"))]
mod native {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{BufferSize, ErrorKind, FromSample, Sample, SampleFormat, SizedSample};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::{Duration, Instant};
    #[cfg(feature = "voice")]
    use zaparoo_app::sounds::Resampler;
    use zaparoo_app::sounds::{at_rate, Frame, Mixer};

    /// How long the device stays open after the last sound. Some HDMI
    /// outputs take one program at a time, so it is never held for good;
    /// a run of presses should not reopen it for each one either.
    const IDLE: Duration = Duration::from_secs(3);

    /// How long to leave a device that would not open. Trying one on every
    /// press would only repeat the wait.
    const RETRY: Duration = Duration::from_secs(10);

    /// About 11 ms at 48 kHz: short enough for a press to feel answered.
    const BUFFER_FRAMES: u32 = 512;

    struct Open {
        /// Playing until dropped.
        _stream: cpal::Stream,
        mixer: Arc<Mutex<Mixer>>,
        rate: u32,
        /// The device went away.
        lost: Arc<AtomicBool>,
        /// When the last sound ends.
        until: Instant,
        #[cfg(feature = "voice")]
        speech: Resampler,
    }

    impl Open {
        /// Something this long was just added.
        fn plays(&mut self, frames: usize) {
            let ends = Instant::now()
                + Duration::from_millis(frames as u64 * 1000 / u64::from(self.rate.max(1)));
            self.until = self.until.max(ends);
        }

        fn mixer(&self) -> std::sync::MutexGuard<'_, Mixer> {
            self.mixer.lock().unwrap_or_else(PoisonError::into_inner)
        }
    }

    #[derive(Default)]
    pub(in crate::sounds) struct Device {
        open: Option<Open>,
        refused: Option<Instant>,
    }

    impl Device {
        /// The open device, or `None` while one that refused is left alone.
        fn opened(&mut self) -> Result<Option<&mut Open>, String> {
            if self
                .open
                .as_ref()
                .is_some_and(|open| open.lost.load(Ordering::Relaxed))
            {
                self.open = None;
            }
            if self.open.is_none() {
                if self.refused.is_some_and(|at| at.elapsed() < RETRY) {
                    return Ok(None);
                }
                match connect() {
                    Ok(open) => {
                        self.refused = None;
                        self.open = Some(open);
                    }
                    Err(e) => {
                        self.refused = Some(Instant::now());
                        return Err(e);
                    }
                }
            }
            Ok(self.open.as_mut())
        }
    }

    impl crate::sounds::Output for Device {
        fn start(&mut self, sound: Arc<[Frame]>) -> Result<(), String> {
            let Some(open) = self.opened()? else {
                return Ok(());
            };
            let sound = if open.rate == zaparoo_app::sounds::RATE {
                sound
            } else {
                at_rate(&sound, open.rate).into()
            };
            open.plays(sound.len());
            open.mixer().start(sound);
            Ok(())
        }

        #[cfg(feature = "voice")]
        fn say(&mut self, speech: &[Frame]) -> Result<(), String> {
            let Some(open) = self.opened()? else {
                return Ok(());
            };
            let speech = open.speech.push(speech);
            let left = {
                let mut mixer = open.mixer();
                mixer.say(&speech);
                mixer.speech_left()
            };
            open.plays(left);
            Ok(())
        }

        #[cfg(feature = "voice")]
        fn hush(&mut self) {
            if let Some(open) = &self.open {
                open.mixer().hush();
            }
        }

        #[cfg(feature = "voice")]
        fn speech_left(&self) -> usize {
            self.open
                .as_ref()
                .map_or(0, |open| open.mixer().speech_left())
        }

        fn run(&mut self) -> Result<Option<Duration>, String> {
            let Some(open) = &self.open else {
                return Ok(None);
            };
            let close = open.until + IDLE;
            let left = close.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.open = None;
                return Ok(None);
            }
            // The speech thread waits for room, so it is told of it in time.
            #[cfg(feature = "voice")]
            if open.mixer().speech_left() > 0 {
                return Ok(Some(left.min(Duration::from_millis(100))));
            }
            Ok(Some(left))
        }

        fn stop(&mut self) {
            self.open = None;
        }
    }

    fn connect() -> Result<Open, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("there is no audio output")?;
        let found = device.default_output_config().map_err(|e| e.to_string())?;
        let mut config = found.config();
        config.buffer_size = BufferSize::Fixed(BUFFER_FRAMES);
        let short = start(&device, config, found.sample_format());
        // Not every device takes a buffer that short.
        short.or_else(|_| start(&device, found.config(), found.sample_format()))
    }

    fn start(
        device: &cpal::Device,
        config: cpal::StreamConfig,
        format: SampleFormat,
    ) -> Result<Open, String> {
        match format {
            SampleFormat::I8 => stream::<i8>(device, config),
            SampleFormat::I16 => stream::<i16>(device, config),
            SampleFormat::I24 => stream::<cpal::I24>(device, config),
            SampleFormat::I32 => stream::<i32>(device, config),
            SampleFormat::U8 => stream::<u8>(device, config),
            SampleFormat::U16 => stream::<u16>(device, config),
            SampleFormat::U32 => stream::<u32>(device, config),
            SampleFormat::F32 => stream::<f32>(device, config),
            SampleFormat::F64 => stream::<f64>(device, config),
            other => Err(format!("the output wants {other} samples")),
        }
    }

    fn stream<T: SizedSample + FromSample<i16>>(
        device: &cpal::Device,
        config: cpal::StreamConfig,
    ) -> Result<Open, String> {
        let mixer = Arc::new(Mutex::new(Mixer::default()));
        let lost = Arc::new(AtomicBool::new(false));
        let channels = usize::from(config.channels).max(1);
        let source = mixer.clone();
        let gone = lost.clone();
        let stream = device
            .build_output_stream(
                config,
                move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
                    let mut mixer = source.lock().unwrap_or_else(PoisonError::into_inner);
                    for frame in out.chunks_mut(channels) {
                        fill(frame, mixer.next_frame());
                    }
                },
                move |e: cpal::Error| match e.kind() {
                    // The stream carries on through these by itself.
                    ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied => {
                        tracing::debug!("menu sounds: {e}");
                    }
                    _ => {
                        tracing::debug!("menu sounds lost their output: {e}");
                        gone.store(true, Ordering::Relaxed);
                    }
                },
                Some(Duration::from_secs(1)),
            )
            .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Open {
            _stream: stream,
            mixer,
            rate: config.sample_rate,
            lost,
            until: Instant::now(),
            #[cfg(feature = "voice")]
            speech: Resampler::new(zaparoo_app::sounds::RATE, config.sample_rate),
        })
    }

    /// One frame for however many channels the device has: mono gets both
    /// sides mixed, and anything past the front pair stays silent.
    fn fill<T: Sample + FromSample<i16>>(out: &mut [T], [left, right]: Frame) {
        if let [only] = out {
            let mixed = i32::midpoint(i32::from(left), i32::from(right));
            *only = i16::try_from(mixed).unwrap_or_default().to_sample();
            return;
        }
        for (channel, sample) in out.iter_mut().enumerate() {
            *sample = match channel {
                0 => left.to_sample(),
                1 => right.to_sample(),
                _ => T::EQUILIBRIUM,
            };
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_frame_fits_any_number_of_channels() {
            let mut mono = [0i16; 1];
            fill(&mut mono, [100, 300]);
            assert_eq!(mono, [200]);
            let mut stereo = [0f32; 2];
            fill(&mut stereo, [i16::MIN, 0]);
            assert!((stereo[0] + 1.0).abs() < f32::EPSILON && stereo[1].abs() < f32::EPSILON);
            let mut surround = [7u8; 6];
            fill(&mut surround, [0, 0]);
            assert_eq!(surround, [128; 6], "silence is the middle of u8");
        }
    }
}

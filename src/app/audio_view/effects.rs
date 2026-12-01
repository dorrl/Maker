use super::wave::{MAX_SAMPLES, too_long};
use std::{f64::consts::PI, io};

const TAPS: usize = 32;
const PHASES: usize = 256;

pub(super) trait Sample: Copy {
    fn amplitude(self) -> f64;
}

impl Sample for f64 {
    fn amplitude(self) -> f64 {
        self
    }
}

impl Sample for f32 {
    fn amplitude(self) -> f64 {
        self.into()
    }
}

impl Sample for i16 {
    fn amplitude(self) -> f64 {
        f64::from(self) / 32768.0
    }
}

pub(super) struct Resampler {
    step: f64,
    kernels: Vec<[f64; TAPS]>,
}

impl Resampler {
    pub fn new(step: f64) -> Self {
        let cutoff = (1.0 / step).min(1.0);
        let kernels = if step == 1.0 {
            Vec::new()
        } else {
            (0..PHASES)
                .map(|phase| {
                    let fraction = phase as f64 / PHASES as f64;
                    let mut kernel = std::array::from_fn(|tap| {
                        let x = tap as f64 - (TAPS / 2 - 1) as f64 - fraction;
                        let sinc = PI * x * cutoff;
                        let window = 0.5 + 0.5 * (PI * x / (TAPS / 2) as f64).cos();
                        window * if sinc == 0.0 { 1.0 } else { sinc.sin() / sinc }
                    });
                    let sum = kernel.iter().sum::<f64>();
                    kernel.iter_mut().for_each(|value| *value /= sum);
                    kernel
                })
                .collect()
        };
        Self { step, kernels }
    }

    pub fn frame(&self, input: &[impl Sample], channels: usize, frame: usize) -> [f64; 2] {
        let frames = input.len() / channels;
        let mut values = [0.0; 2];
        if self.kernels.is_empty() {
            let start = frame.min(frames - 1) * channels;
            for (value, &sample) in values.iter_mut().zip(&input[start..start + channels]) {
                *value = sample.amplitude();
            }
            return values;
        }
        let position = frame as f64 * self.step;
        let phase = (position.fract() * PHASES as f64) as usize;
        let start = position as isize - (TAPS / 2 - 1) as isize;
        for (tap, &weight) in self.kernels[phase].iter().enumerate() {
            let start = (start + tap as isize).clamp(0, frames as isize - 1) as usize * channels;
            for channel in 0..channels {
                values[channel] += input[start + channel].amplitude() * weight;
            }
        }
        values.map(|sample| if sample.is_finite() { sample } else { 0.0 })
    }
}

pub(super) fn converted_frames(frames: usize, step: f64) -> usize {
    if frames == 0 {
        0
    } else {
        (frames as f64 / step).round().max(1.0) as usize
    }
}

pub(super) fn convert(
    input: &[impl Sample],
    from_channels: usize,
    to_channels: usize,
    step: f64,
    frames: usize,
) -> Vec<f64> {
    let mut output = Vec::with_capacity(frames * to_channels);
    append_converted(&mut output, input, from_channels, to_channels, step, frames);
    output
}

pub(super) fn append_converted(
    output: &mut Vec<f64>,
    input: &[impl Sample],
    from_channels: usize,
    to_channels: usize,
    step: f64,
    frames: usize,
) {
    output.reserve(frames * to_channels);
    let resampler = Resampler::new(step);
    for frame in 0..frames {
        let [left, right] = resampler.frame(input, from_channels, frame);
        match (from_channels, to_channels) {
            (2, 1) => output.push(left * 0.5 + right * 0.5),
            (1, 2) => output.extend([left, left]),
            (1, 1) => output.push(left),
            _ => output.extend([left, right]),
        }
    }
}

pub(super) fn apply(
    input: Vec<f64>,
    channels: usize,
    rate: u32,
    semitones: f64,
    speed: f64,
    gain: f64,
) -> io::Result<Vec<f64>> {
    let frames = input.len() / channels;
    let pitch = 2.0_f64.powf(semitones / 12.0);
    let output_frames = converted_frames(frames, speed);
    if output_frames * channels > MAX_SAMPLES {
        return Err(too_long());
    }
    let pitched = if pitch == 1.0 {
        input
    } else {
        let pitched = convert(
            &input,
            channels,
            channels,
            pitch,
            converted_frames(frames, pitch),
        );
        drop(input);
        pitched
    };
    let mut output = stretch(pitched, channels, rate, output_frames);
    if gain == 0.0 {
        output.fill(0.0);
    } else if gain != 1.0 {
        for sample in &mut output {
            *sample = (*sample * gain).clamp(-f64::MAX, f64::MAX);
        }
    }
    Ok(output)
}

// Waveform similarity overlap-add keeps the pitch of the resampled input while changing its duration.
fn stretch(input: Vec<f64>, channels: usize, rate: u32, frames: usize) -> Vec<f64> {
    let source_frames = input.len() / channels;
    if source_frames == frames {
        return input;
    }
    let hop = ((rate as usize * 15 / 1000).min(source_frames / 4)).min(frames / 4);
    if hop < 4 {
        return convert(
            &input,
            channels,
            channels,
            source_frames as f64 / frames as f64,
            frames,
        );
    }
    let grain = 2 * hop;
    let last_source = source_frames - grain;
    let last_output = frames - grain;
    let search = (rate as usize * 8 / 1000).min(hop);
    let stride = (rate as usize / 8_000).max(1);
    let mut output = Vec::with_capacity(frames * channels);
    output.extend_from_slice(&input[..grain * channels]);
    let mut position = 0;
    while position < last_output {
        position = (position + hop).min(last_output);
        let overlap = output.len() / channels - position;
        let tail = &mut output[position * channels..];
        let expected = (position as u64 * last_source as u64 / last_output as u64) as usize;
        let source = if position == last_output {
            last_source
        } else {
            align(
                &input,
                tail,
                channels,
                expected,
                search,
                last_source,
                stride,
            )
        };
        let segment = &input[source * channels..(source + grain) * channels];
        for (index, (old, &next)) in tail.iter_mut().zip(segment).enumerate() {
            let weight = (index / channels + 1) as f64 / (overlap + 1) as f64;
            *old = *old * (1.0 - weight) + next * weight;
        }
        output.extend_from_slice(&segment[overlap * channels..]);
    }
    output
}

fn align(
    input: &[f64],
    tail: &[f64],
    channels: usize,
    center: usize,
    radius: usize,
    last: usize,
    stride: usize,
) -> usize {
    let from = center.saturating_sub(radius);
    let to = center.saturating_add(radius).min(last);
    let score = |position: usize| {
        let start = position * channels;
        let mut cross = 0.0;
        let mut energy = 0.0;
        for index in (0..tail.len()).step_by(stride * channels) {
            for channel in 0..channels {
                let current = input[start + index + channel];
                cross += tail[index + channel] * current;
                energy += current * current;
            }
        }
        if energy > 1e-20 {
            cross / energy.sqrt()
        } else {
            0.0
        }
    };
    let mut best = center;
    let mut best_score = score(center);
    for position in (from..=to).step_by(stride) {
        let candidate = score(position);
        if candidate > best_score {
            best = position;
            best_score = candidate;
        }
    }
    for position in best.saturating_sub(stride).max(from)..=(best + stride).min(to) {
        let candidate = score(position);
        if candidate > best_score {
            best = position;
            best_score = candidate;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pitch_and_speed_can_be_changed_independently() -> io::Result<()> {
        let rate = 16_000;
        let input: Vec<_> = (0..rate)
            .map(|frame| (2.0 * PI * 220.0 * f64::from(frame) / f64::from(rate)).sin())
            .collect();
        for (pitch, speed, frequency) in
            [(12.0, 1.0, 440.0), (0.0, 1.5, 220.0), (-12.0, 0.75, 110.0)]
        {
            let output = apply(input.clone(), 1, rate, pitch, speed, 1.0)?;
            assert_eq!(output.len(), converted_frames(input.len(), speed));
            let middle = &output[output.len() / 4..output.len() * 3 / 4];
            let cycles = middle
                .windows(2)
                .filter(|pair| pair[0] <= 0.0 && pair[1] > 0.0)
                .count();
            let actual = cycles as f64 * f64::from(rate) / middle.len() as f64;
            assert!(
                (actual - frequency).abs() < 5.0,
                "{actual} Hz, expected {frequency}"
            );
        }
        Ok(())
    }
}

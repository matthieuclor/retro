#[derive(Debug, Clone, Default, PartialEq)]
pub struct Resampler {
    position: f64,
    previous: [f32; 2],
}

impl Resampler {
    pub fn resample(
        &mut self,
        input: &[[f32; 2]],
        input_rate: u32,
        output_rate: u32,
        output: &mut Vec<f32>,
    ) {
        let Some(&last) = input.last() else {
            return;
        };
        if input_rate == 0 || output_rate == 0 {
            return;
        }
        let step = f64::from(input_rate) / f64::from(output_rate);
        let length = input.len() as f64;
        let sample = |index: usize| match index {
            0 => self.previous,
            index => input[index - 1],
        };
        let mut position = self.position;
        while position < length {
            let index = position as usize;
            let fraction = (position - index as f64) as f32;
            let [left, right] = sample(index);
            let [next_left, next_right] = sample(index + 1);
            output.push(left + (next_left - left) * fraction);
            output.push(right + (next_right - right) * fraction);
            position += step;
        }
        self.position = position - length;
        self.previous = last;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolates_between_consecutive_frames() {
        let mut resampler = Resampler::default();
        let mut output = Vec::new();

        resampler.resample(&[[1.0, -1.0], [0.0, 0.0]], 1, 2, &mut output);

        assert_eq!(output, [0.0, 0.0, 0.5, -0.5, 1.0, -1.0, 0.5, -0.5]);
    }

    #[test]
    fn carries_its_position_across_calls() {
        let mut resampler = Resampler::default();
        let mut output = Vec::new();

        resampler.resample(&[[1.0, 1.0], [2.0, 2.0], [3.0, 3.0]], 3, 2, &mut output);
        resampler.resample(&[[4.0, 4.0], [5.0, 5.0], [6.0, 6.0]], 3, 2, &mut output);

        assert_eq!(output, [0.0, 0.0, 1.5, 1.5, 3.0, 3.0, 4.5, 4.5]);
    }

    #[test]
    fn ignores_empty_input_and_unknown_rates() {
        let mut resampler = Resampler::default();
        let mut output = Vec::new();

        resampler.resample(&[], 1, 1, &mut output);
        resampler.resample(&[[1.0, 1.0]], 0, 1, &mut output);
        resampler.resample(&[[1.0, 1.0]], 1, 0, &mut output);

        assert!(output.is_empty());
        assert_eq!(resampler, Resampler::default());
    }
}

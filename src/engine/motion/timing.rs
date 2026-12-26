//! Animation timing and easing, sampled without state.
//! https://www.w3.org/TR/web-animations-1/#core-animation-effect-calculations

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Normal,
    Reverse,
    Alternate,
    AlternateReverse,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    Linear,
    CubicBezier([f64; 4]),
    /// Steps, and whether a jump happens at the start and at the end of the interval.
    Steps(u32, bool, bool),
}

impl Easing {
    pub fn is_valid(self) -> bool {
        match self {
            Self::Linear => true,
            Self::CubicBezier([x1, y1, x2, y2]) => {
                [x1, x2].iter().all(|x| (0.0..=1.0).contains(x)) && y1.is_finite() && y2.is_finite()
            }
            Self::Steps(count, start, end) => count > u32::from(!start && !end),
        }
    }

    /// The normalized text that `normalize_easing` returns. `linear()` with stops is left to the
    /// renderer.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let easing = match text {
            "linear" => Self::Linear,
            "ease" => Self::CubicBezier([0.25, 0.1, 0.25, 1.0]),
            "ease-in" => Self::CubicBezier([0.42, 0.0, 1.0, 1.0]),
            "ease-out" => Self::CubicBezier([0.0, 0.0, 0.58, 1.0]),
            "ease-in-out" => Self::CubicBezier([0.42, 0.0, 0.58, 1.0]),
            "step-start" => Self::Steps(1, true, false),
            "step-end" => Self::Steps(1, false, true),
            _ => Self::parse_function(text)?,
        };
        easing.is_valid().then_some(easing)
    }

    fn parse_function(text: &str) -> Option<Self> {
        let (name, arguments) = text.strip_suffix(')')?.split_once('(')?;
        let mut arguments = arguments.split(',').map(str::trim);
        match name {
            "cubic-bezier" => {
                let mut values = [0.0; 4];
                for value in &mut values {
                    *value = arguments.next()?.parse().ok()?;
                }
                Some(Self::CubicBezier(values))
            }
            "steps" => {
                let count = arguments.next()?.parse().ok()?;
                let (start, end) = step_jumps(arguments.next().unwrap_or("end"))?;
                Some(Self::Steps(count, start, end))
            }
            _ => None,
        }
    }

    pub fn at(self, progress: f64) -> f64 {
        match self {
            Self::Linear => progress,
            Self::CubicBezier(points) => cubic_bezier(points, progress),
            Self::Steps(count, start, end) => {
                if progress >= 1.0 {
                    return 1.0;
                }
                let count = f64::from(count);
                let jumps = count - 1.0 + f64::from(u8::from(start)) + f64::from(u8::from(end));
                let step = (progress * count).floor() + f64::from(u8::from(start));
                (step / jumps).min(1.0)
            }
        }
    }
}

/// Whether a step position jumps at the start and at the end of the interval.
fn step_jumps(position: &str) -> Option<(bool, bool)> {
    match position {
        "start" | "jump-start" => Some((true, false)),
        "end" | "jump-end" => Some((false, true)),
        "jump-both" => Some((true, true)),
        "jump-none" => Some((false, false)),
        _ => None,
    }
}

/// https://www.w3.org/TR/css-easing-1/#cubic-bezier-easing-functions
fn cubic_bezier([x1, y1, x2, y2]: [f64; 4], progress: f64) -> f64 {
    if progress < 0.0 {
        let slope = if x1 > 0.0 {
            y1 / x1
        } else if x2 > 0.0 {
            y2 / x2
        } else {
            1.0
        };
        return progress * slope;
    }
    if progress > 1.0 {
        let slope = if x2 < 1.0 {
            (1.0 - y2) / (1.0 - x2)
        } else if x1 < 1.0 {
            (1.0 - y1) / (1.0 - x1)
        } else {
            1.0
        };
        return 1.0 + (progress - 1.0) * slope;
    }
    let curve = |a: f64, b: f64, t: f64| {
        let s = 1.0 - t;
        3.0 * s * s * t * a + 3.0 * s * t * t * b + t * t * t
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..24 {
        let middle = (low + high) / 2.0;
        if curve(x1, x2, middle) < progress {
            low = middle;
        } else {
            high = middle;
        }
    }
    curve(y1, y2, (low + high) / 2.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    /// The shared-clock microsecond at which the animation's local time was `hold`.
    pub anchor: i64,
    /// Milliseconds of local time.
    pub hold: f64,
    pub rate: f64,
    pub delay: f64,
    pub duration: f64,
    /// May be infinite.
    pub iterations: f64,
    pub iteration_start: f64,
    pub direction: Direction,
    /// Whether the first keyframe already applies during the delay.
    pub fills_backwards: bool,
    pub easing: Easing,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sampled {
    /// `None` while the effect does not apply.
    pub progress: Option<f64>,
    /// Whether a later sample can differ.
    pub running: bool,
}

impl Timing {
    pub fn is_valid(&self) -> bool {
        self.duration > 0.0
            && self.iterations > 0.0
            && self.iteration_start >= 0.0
            && self.rate != 0.0
            && [
                self.hold,
                self.rate,
                self.delay,
                self.duration,
                self.iteration_start,
            ]
            .iter()
            .all(|value| value.is_finite())
            && self.easing.is_valid()
    }

    pub fn sample(&self, now: i64) -> Sampled {
        let elapsed = now.saturating_sub(self.anchor) as f64 / 1000.0;
        let active = self.hold + elapsed * self.rate - self.delay;
        let length = self.duration * self.iterations;
        let forwards = self.rate > 0.0;
        if active < 0.0 {
            // Played backwards, the effect has ended here. Its last value stays up until the
            // renderer has seen the end too, as it does past the other end below.
            let applies = self.fills_backwards || !forwards;
            return Sampled {
                progress: applies.then(|| self.progress(0.0, false)),
                running: forwards,
            };
        }
        let ended = active >= length;
        Sampled {
            progress: Some(self.progress(active.min(length), ended)),
            running: !ended || !forwards,
        }
    }

    fn progress(&self, active: f64, ended: bool) -> f64 {
        let overall = active / self.duration + self.iteration_start;
        let mut simple = overall.fract();
        let mut iteration = overall.floor();
        if simple == 0.0 && ended {
            simple = 1.0;
            iteration -= 1.0;
        }
        let odd = iteration.rem_euclid(2.0) == 1.0;
        let reversed = match self.direction {
            Direction::Normal => false,
            Direction::Reverse => true,
            Direction::Alternate => odd,
            Direction::AlternateReverse => !odd,
        };
        self.easing.at(if reversed { 1.0 - simple } else { simple })
    }
}

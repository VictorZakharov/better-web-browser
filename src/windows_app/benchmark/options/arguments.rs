//! Options that only mean something together with `--benchmark`.

use super::*;
use input::{
    control_value_input, key_input, key_state_input, pause_input, point_input, scroll_input,
    wheel_input,
};

type NavigationInput = fn(&str, &str) -> Result<BenchmarkNavigation, String>;

/// Options as given, before their defaults and combinations are resolved.
#[derive(Default)]
pub(super) struct BenchmarkArguments {
    pub(super) url: Option<String>,
    pub(super) dpi_override: Option<u32>,
    output: Option<PathBuf>,
    screenshot: Option<PathBuf>,
    filmstrip_directory: Option<PathBuf>,
    filmstrip_interval_ms: Option<u64>,
    filmstrip_duration_ms: Option<u64>,
    settle_ms: Option<u64>,
    completion_marker: Option<String>,
    completion_title: Option<String>,
    scroll_samples: Option<u64>,
    early_scroll: bool,
    native_paint: bool,
    audio_output_probe: bool,
    diagnostic_selectors: Vec<String>,
    navigation_targets: Vec<BenchmarkNavigation>,
    navigation_delay_ms: Option<u64>,
    initial_action_delay_ms: Option<u64>,
    window_width_dip: Option<i32>,
    window_height_dip: Option<i32>,
}

impl BenchmarkArguments {
    /// Stores `option` and the values it takes from `arguments`.
    /// Returns `false` when it is not a benchmark option.
    pub(super) fn accept(
        &mut self,
        option: &str,
        arguments: &mut impl Iterator<Item = String>,
    ) -> Result<bool, String> {
        if let Some(flag) = self.flag(option) {
            *flag = true;
        } else if let Some(path) = self.path(option) {
            *path = Some(PathBuf::from(required(arguments, option)?));
        } else if let Some(input) = page_navigation(option).or_else(|| pointer_or_key(option)) {
            let value = required(arguments, option)?;
            self.navigation_targets.push(input(&value, option)?);
        } else {
            return Ok(self.accept_number(option, arguments)?
                || self.accept_condition(option, arguments)?
                || self.accept_selector(option, arguments)?);
        }
        Ok(true)
    }

    fn accept_number(
        &mut self,
        option: &str,
        arguments: &mut impl Iterator<Item = String>,
    ) -> Result<bool, String> {
        if let Some((value, minimum, maximum)) = self.clamped_number(option) {
            *value = Some(number::<u64>(arguments, option)?.clamp(minimum, maximum));
        } else if let Some((value, minimum, maximum)) = self.window_dimension(option) {
            *value = Some(number::<i32>(arguments, option)?.clamp(minimum, maximum));
        } else if option == "--initial-action-delay-ms" {
            self.initial_action_delay_ms = Some(action_delay(number(arguments, option)?)?);
        } else if option == "--device-scale-factor" {
            self.dpi_override = Some(scaled_dpi(number(arguments, option)?)?);
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    fn flag(&mut self, option: &str) -> Option<&mut bool> {
        match option {
            "--early-scroll-trace" => Some(&mut self.early_scroll),
            "--native-paint-trace" => Some(&mut self.native_paint),
            "--audio-output-probe" => Some(&mut self.audio_output_probe),
            _ => None,
        }
    }

    fn path(&mut self, option: &str) -> Option<&mut Option<PathBuf>> {
        match option {
            "--output" => Some(&mut self.output),
            "--screenshot" => Some(&mut self.screenshot),
            "--filmstrip-directory" => Some(&mut self.filmstrip_directory),
            _ => None,
        }
    }

    fn clamped_number(&mut self, option: &str) -> Option<(&mut Option<u64>, u64, u64)> {
        match option {
            "--filmstrip-interval-ms" => Some((&mut self.filmstrip_interval_ms, 100, 10_000)),
            "--filmstrip-duration-ms" => Some((&mut self.filmstrip_duration_ms, 100, 60_000)),
            // Playback endurance checks must outlive a short initial buffer.
            "--settle-ms" => Some((&mut self.settle_ms, 100, 600_000)),
            "--scroll-samples" => Some((&mut self.scroll_samples, 1, 120)),
            "--navigation-delay-ms" => Some((&mut self.navigation_delay_ms, 0, 60_000)),
            _ => None,
        }
    }

    fn window_dimension(&mut self, option: &str) -> Option<(&mut Option<i32>, i32, i32)> {
        match option {
            "--window-width" => Some((&mut self.window_width_dip, 320, 7680)),
            "--window-height" => Some((&mut self.window_height_dip, 240, 4320)),
            _ => None,
        }
    }

    /// Accepts the page address and completion conditions of the run.
    fn accept_condition(
        &mut self,
        option: &str,
        arguments: &mut impl Iterator<Item = String>,
    ) -> Result<bool, String> {
        match option {
            "--benchmark" => self.url = Some(required(arguments, option)?),
            "--completion-marker" => {
                self.completion_marker = Some(non_empty(option, required(arguments, option)?)?);
            }
            "--completion-title" => {
                self.completion_title = Some(completion_title(required(arguments, option)?)?);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Accepts the options that also add an element to the diagnostics.
    fn accept_selector(
        &mut self,
        option: &str,
        arguments: &mut impl Iterator<Item = String>,
    ) -> Result<bool, String> {
        match option {
            "--diagnostic-selector" => {
                let selector = visible_selector(arguments, option)?;
                self.push_diagnostic_selector(selector)?;
            }
            "--activate-selector-after-ready" => {
                let selector = visible_selector(arguments, option)?;
                self.observe_selector(&selector)?;
                self.navigation_targets
                    .push(BenchmarkNavigation::ActivateSelector(selector));
            }
            "--set-control-value-after-ready" => {
                let selector = required(arguments, option)?;
                let value = required(arguments, option)?;
                self.navigation_targets
                    .push(control_value_input(&selector, &value)?);
                self.observe_selector(&selector)?;
            }
            "--back-after-ready" => self
                .navigation_targets
                .push(BenchmarkNavigation::HistoryBack),
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn push_diagnostic_selector(&mut self, selector: String) -> Result<(), String> {
        self.diagnostic_selectors.push(selector);
        diagnostics::validate_selector_count(&self.diagnostic_selectors)
    }

    fn observe_selector(&mut self, selector: &String) -> Result<(), String> {
        if self.diagnostic_selectors.contains(selector) {
            return Ok(());
        }
        self.push_diagnostic_selector(selector.clone())
    }

    pub(super) fn check_completion_condition(&self) -> Result<(), String> {
        if self.completion_title.is_some() && self.completion_marker.is_some() {
            return Err(
                "Choose one completion condition: --completion-title or --completion-marker".into(),
            );
        }
        Ok(())
    }

    pub(super) fn into_run(
        self,
        url: String,
        process_started: Instant,
    ) -> Result<BenchmarkRun, String> {
        let output = self
            .output
            .ok_or_else(|| "benchmark mode requires --output <result.json>".to_string())?;
        let mut benchmark = BenchmarkRun::new(
            url,
            output,
            self.screenshot,
            Duration::from_millis(self.settle_ms.unwrap_or(2_000)),
            self.completion_marker,
            self.scroll_samples.unwrap_or(0) as usize,
            self.early_scroll,
            self.diagnostic_selectors,
            self.window_width_dip.unwrap_or(DEFAULT_WINDOW_WIDTH_DIP),
            self.window_height_dip.unwrap_or(DEFAULT_WINDOW_HEIGHT_DIP),
            process_started,
        );
        benchmark.navigation_targets = self.navigation_targets;
        benchmark.completion_title = self.completion_title;
        benchmark.native_paint = self.native_paint.then(Default::default);
        benchmark.audio_output_probe = self.audio_output_probe;
        benchmark.navigation_delay = Duration::from_millis(self.navigation_delay_ms.unwrap_or(0));
        benchmark.initial_action_delay = self
            .initial_action_delay_ms
            .filter(|delay| *delay > 0)
            .map(Duration::from_millis);
        benchmark.filmstrip = self
            .filmstrip_directory
            .map(|directory| {
                super::super::filmstrip::Filmstrip::new(
                    directory,
                    Duration::from_millis(self.filmstrip_interval_ms.unwrap_or(500)),
                    Duration::from_millis(self.filmstrip_duration_ms.unwrap_or(10_000)),
                )
            })
            .transpose()?;
        if benchmark.filmstrip.is_none()
            && (self.filmstrip_interval_ms.is_some() || self.filmstrip_duration_ms.is_some())
        {
            return Err("filmstrip timing requires --filmstrip-directory".into());
        }
        Ok(benchmark)
    }

    pub(super) fn reject_benchmark_only_options(&self) -> Result<(), String> {
        let filmstrip = self.filmstrip_directory.is_some()
            || self.filmstrip_interval_ms.is_some()
            || self.filmstrip_duration_ms.is_some();
        let navigation = !self.navigation_targets.is_empty()
            || self.navigation_delay_ms.is_some_and(|delay| delay > 0)
            || self.initial_action_delay_ms.is_some();
        let dimensions = self.window_width_dip.is_some() || self.window_height_dip.is_some();
        let requirements = [
            (
                self.dpi_override.is_some(),
                "--device-scale-factor requires",
            ),
            (self.screenshot.is_some(), "--screenshot requires"),
            (filmstrip, "filmstrip options require"),
            (self.scroll_samples.is_some(), "--scroll-samples requires"),
            (self.native_paint, "--native-paint-trace requires"),
            (self.audio_output_probe, "--audio-output-probe requires"),
            (
                self.completion_marker.is_some(),
                "--completion-marker requires",
            ),
            (
                self.completion_title.is_some(),
                "--completion-title requires",
            ),
            (self.early_scroll, "--early-scroll-trace requires"),
            (
                !self.diagnostic_selectors.is_empty(),
                "--diagnostic-selector requires",
            ),
            (navigation, "benchmark navigation options require"),
            (dimensions, "--window-width and --window-height require"),
        ];
        match requirements.iter().find(|(given, _)| *given) {
            Some((_, subject)) => Err(format!("{subject} --benchmark")),
            None => Ok(()),
        }
    }
}

fn page_navigation(option: &str) -> Option<NavigationInput> {
    Some(match option {
        "--navigate-after-ready" => |value, _| Ok(BenchmarkNavigation::Address(value.to_string())),
        "--browser-action-after-ready" => |value, _| {
            super::super::navigation::BrowserAction::parse(value).map(BenchmarkNavigation::Browser)
        },
        "--activate-link-after-ready" => {
            |value, _| Ok(BenchmarkNavigation::ActivateLink(value.to_string()))
        }
        "--pause-after-ready" => |value, _| pause_input(value),
        _ => return None,
    })
}

fn pointer_or_key(option: &str) -> Option<NavigationInput> {
    Some(match option {
        "--click-after-ready" | "--move-after-ready" => point_input,
        "--key-after-ready" => |value, _| key_input(value),
        "--key-down-after-ready" => |value, _| key_state_input(value, true),
        "--key-up-after-ready" => |value, _| key_state_input(value, false),
        "--scroll-after-ready" => |value, _| scroll_input(value),
        "--wheel-after-ready" => |value, _| wheel_input(value),
        _ => return None,
    })
}

fn scaled_dpi(scale: f64) -> Result<u32, String> {
    if !scale.is_finite() || !(1.0..=4.0).contains(&scale) {
        return Err("--device-scale-factor must be between 1 and 4".into());
    }
    Ok((scale * f64::from(DEFAULT_DPI)).round() as u32)
}

fn action_delay(delay: u64) -> Result<u64, String> {
    if delay > 60_000 {
        return Err("--initial-action-delay-ms must be between 0 and 60000".into());
    }
    Ok(delay)
}

fn completion_title(title: String) -> Result<String, String> {
    if title.len() > diagnostics::MAX_DIAGNOSTIC_TITLE_BYTES {
        return Err("--completion-title exceeds the diagnostic title limit".into());
    }
    Ok(title)
}

fn non_empty(option: &str, value: String) -> Result<String, String> {
    if value.is_empty() {
        return Err(format!("{option} cannot be empty"));
    }
    Ok(value)
}

fn visible_selector(
    arguments: &mut impl Iterator<Item = String>,
    option: &str,
) -> Result<String, String> {
    let selector = required(arguments, option)?;
    if selector.trim().is_empty() {
        return Err(format!("{option} cannot be empty"));
    }
    Ok(selector)
}

fn required(arguments: &mut impl Iterator<Item = String>, option: &str) -> Result<String, String> {
    arguments
        .next()
        .ok_or_else(|| format!("{option} requires a value"))
}

fn number<T>(arguments: &mut impl Iterator<Item = String>, option: &str) -> Result<T, String>
where
    T: std::str::FromStr,
{
    required(arguments, option)?
        .parse()
        .map_err(|_| format!("{option} requires a number"))
}

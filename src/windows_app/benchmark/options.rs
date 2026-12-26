//! Command-line parsing for interactive launch and hidden benchmark modes.

use super::super::*;
use super::{BenchmarkRun, diagnostics, navigation::BenchmarkNavigation};
mod arguments;
mod input;
use arguments::BenchmarkArguments;

pub(in crate::windows_app) struct LaunchOptions {
    pub(in crate::windows_app) startup_url: Option<String>,
    pub(in crate::windows_app) open_task_manager: bool,
    pub(in crate::windows_app) benchmark: Option<BenchmarkRun>,
    pub(in crate::windows_app) dpi_override: Option<u32>,
}

impl LaunchOptions {
    pub(in crate::windows_app) unsafe fn initial_dpi(&self) -> u32 {
        self.dpi_override
            .unwrap_or_else(|| unsafe { GetDpiForSystem().max(DEFAULT_DPI) })
    }
    pub(in crate::windows_app) fn parse(process_started: Instant) -> Result<Self, String> {
        Self::parse_from(process_started, std::env::args().skip(1))
    }

    pub(in crate::windows_app) fn window_dimensions(&self) -> (i32, i32) {
        self.benchmark
            .as_ref()
            .map(|benchmark| (benchmark.window_width_dip, benchmark.window_height_dip))
            .unwrap_or((DEFAULT_WINDOW_WIDTH_DIP, DEFAULT_WINDOW_HEIGHT_DIP))
    }

    pub(in crate::windows_app::benchmark) fn parse_from(
        process_started: Instant,
        arguments: impl IntoIterator<Item = String>,
    ) -> Result<Self, String> {
        let mut arguments = arguments.into_iter();
        let mut startup_url = None;
        let mut open_task_manager = false;
        let mut parsed = BenchmarkArguments::default();

        while let Some(argument) = arguments.next() {
            if parsed.accept(&argument, &mut arguments)? {
                continue;
            }
            match argument.as_str() {
                "--task-manager" => open_task_manager = true,
                option if option.starts_with('-') => {
                    return Err(format!("unknown option: {option}"));
                }
                url => startup_url = Some(url.to_string()),
            }
        }

        parsed.check_completion_condition()?;
        let dpi_override = parsed.dpi_override;
        let benchmark = if let Some(url) = parsed.url.take() {
            startup_url = Some(url.clone());
            Some(parsed.into_run(url, process_started)?)
        } else {
            parsed.reject_benchmark_only_options()?;
            None
        };

        Ok(Self {
            startup_url,
            open_task_manager,
            benchmark,
            dpi_override,
        })
    }
}

#[cfg(test)]
mod tests;

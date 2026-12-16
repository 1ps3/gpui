use std::{
    sync::LazyLock,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use gpui::FrameRequestSource;
use gpui_util::ResultExt;
use windows::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{DWM_TIMING_INFO, DwmFlush, DwmGetCompositionTimingInfo},
    System::Performance::QueryPerformanceFrequency,
};

static QPC_TICKS_PER_SECOND: LazyLock<u64> = LazyLock::new(|| {
    let mut frequency = 0;
    // SAFETY: The output pointer is valid for the duration of the call.
    if unsafe { QueryPerformanceFrequency(&mut frequency) }.is_err() {
        return 0;
    }
    frequency.try_into().unwrap_or_default()
});

const VSYNC_INTERVAL_THRESHOLD: Duration = Duration::from_millis(1);
const DEFAULT_VSYNC_INTERVAL: Duration = Duration::from_micros(16_666); // ~60Hz

pub(crate) struct VSyncProvider {
    interval: Duration,
    f: Box<dyn Fn() -> bool>,
}

impl VSyncProvider {
    pub(crate) fn new() -> Self {
        let interval = get_dwm_interval()
            .context("Failed to get DWM interval")
            .log_err()
            .unwrap_or(DEFAULT_VSYNC_INTERVAL);
        let f = Box::new(|| unsafe { DwmFlush().is_ok() });
        Self { interval, f }
    }

    pub(crate) fn wait_for_vsync(&self) -> FrameRequestSource {
        let vsync_start = Instant::now();
        let wait_succeeded = (self.f)();
        let elapsed = vsync_start.elapsed();
        // DwmFlush and DCompositionWaitForCompositorClock returns very early
        // instead of waiting until vblank when the monitor goes to sleep or is
        // unplugged (nothing to present due to desktop occlusion). We use 1ms as
        // a threshold for the duration of the wait functions and fallback to
        // Sleep() if it returns before that. This could happen during normal
        // operation for the first call after the vsync thread becomes non-idle,
        // but it shouldn't happen often.
        if !wait_succeeded || elapsed < VSYNC_INTERVAL_THRESHOLD {
            log::trace!("VSyncProvider::wait_for_vsync() took less time than expected");
            std::thread::sleep(self.interval);
            FrameRequestSource::LocalSchedule
        } else {
            FrameRequestSource::NativeCallback
        }
    }
}

fn get_dwm_interval() -> Result<Duration> {
    let mut timing_info = DWM_TIMING_INFO {
        cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut timing_info) }?;
    Ok(refresh_interval(
        timing_info.qpcRefreshPeriod,
        *QPC_TICKS_PER_SECOND,
        timing_info.rateRefresh.uiNumerator,
        timing_info.rateRefresh.uiDenominator,
    ))
}

fn refresh_interval(period: u64, frequency: u64, numerator: u32, denominator: u32) -> Duration {
    // DWM has reported a qpcRefreshPeriod of 60 ticks. In that case use the
    // refresh rate in frames per second, inverted to seconds per frame.
    retrieve_duration(period, frequency)
        .or_else(|| retrieve_duration(denominator.into(), numerator.into()))
        .unwrap_or(DEFAULT_VSYNC_INTERVAL)
}

fn retrieve_duration(counts: u64, ticks_per_second: u64) -> Option<Duration> {
    // Scale before dividing. The frequency may be below one MHz or fractional
    // in MHz. Reject implausible intervals before narrowing or sleeping.
    let micros = (u128::from(counts) * 1_000_000).checked_div(ticks_per_second.into())?;
    (VSYNC_INTERVAL_THRESHOLD.as_micros()..=Duration::from_secs(1).as_micros())
        .contains(&micros)
        .then(|| Duration::from_micros(micros as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_refresh_rate_uses_the_full_ratio() {
        assert_eq!(
            refresh_interval(60, 10_000_000, 60_000, 1001),
            Duration::from_micros(16_683)
        );
        assert_eq!(refresh_interval(0, 0, 144, 1), Duration::from_micros(6_944));
    }

    #[test]
    fn qpc_frequency_need_not_be_a_whole_number_of_mhz() {
        for (period, frequency) in [
            (240_000, 14_400_000),
            (4_000, 240_000),
            (166_666, 10_000_000),
        ] {
            assert_eq!(
                refresh_interval(period, frequency, 120, 1),
                Duration::from_micros(16_666)
            );
        }
    }

    #[test]
    fn invalid_timing_cannot_produce_a_zero_or_unbounded_sleep() {
        assert_eq!(
            refresh_interval(u64::MAX, 1, 120, 1),
            Duration::from_micros(8_333)
        );
        assert_eq!(
            refresh_interval(u64::MAX, u64::MAX, 0, 0),
            Duration::from_secs(1)
        );
        assert_eq!(refresh_interval(1, 1000, 0, 0), VSYNC_INTERVAL_THRESHOLD);
        for (numerator, denominator) in [(0, 1), (60, 0), (0, 0), (1, u32::MAX), (u32::MAX, 1)] {
            assert_eq!(
                refresh_interval(1, 0, numerator, denominator),
                DEFAULT_VSYNC_INTERVAL
            );
        }
    }

    #[test]
    fn successful_compositor_wait_reports_native_callback() {
        let provider = VSyncProvider {
            interval: Duration::ZERO,
            f: Box::new(|| {
                std::thread::sleep(VSYNC_INTERVAL_THRESHOLD * 2);
                true
            }),
        };

        assert_eq!(
            provider.wait_for_vsync(),
            FrameRequestSource::NativeCallback
        );
    }

    #[test]
    fn failed_compositor_wait_reports_local_schedule_even_after_threshold() {
        let provider = VSyncProvider {
            interval: Duration::ZERO,
            f: Box::new(|| {
                std::thread::sleep(VSYNC_INTERVAL_THRESHOLD * 2);
                false
            }),
        };

        assert_eq!(provider.wait_for_vsync(), FrameRequestSource::LocalSchedule);
    }
}

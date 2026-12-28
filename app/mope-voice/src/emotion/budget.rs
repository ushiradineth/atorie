use std::time::{Duration, Instant};

/// Charge wall time conservatively for the worker and its single inference thread.
/// Repay four times each work interval before more DSP; idle capture time repays debt.
#[derive(Default)]
pub(super) struct Budget {
    ready: Option<Instant>,
    /// Experiments replay decisions faster than real time; decisions never depend on this.
    #[cfg(test)]
    pub(super) unthrottled: bool,
}
impl Budget {
    pub fn wait(&self) {
        if let Some(at) = self.ready {
            std::thread::sleep(at.saturating_duration_since(Instant::now()));
        }
    }
    pub fn charge(&mut self, start: Instant) {
        #[cfg(test)]
        if self.unthrottled {
            return;
        }
        self.ready = Some(Instant::now() + Self::rest(start.elapsed()));
    }
    pub fn rest(work: Duration) -> Duration {
        work * 4
    }
}

pub(super) fn lower_priority() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        // SAFETY: the pseudo-handle always refers to the calling worker.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL).is_ok() }
    }
    #[cfg(target_os = "macos")]
    {
        // Utility QoS is below the default class, without background I/O throttling.
        // SAFETY: this changes only the calling thread, with a valid QoS class.
        unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0) == 0 }
    }
    #[cfg(target_os = "linux")]
    {
        // SAFETY: tid 0 selects only this Linux thread.
        unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) == 0 }
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        false
    }
}

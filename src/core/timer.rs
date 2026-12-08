/// RAII guard that requests a 1 ms system timer resolution on Windows while held.
#[derive(Debug)]
pub struct HighResTimerGuard {
    active: bool,
}

impl HighResTimerGuard {
    /// Acquires high-resolution timer period (1 ms on Windows; no-op on other platforms).
    pub fn acquire() -> Self {
        #[cfg(windows)]
        {
            // SAFETY: `timeBeginPeriod(1)` is a process-wide WinMM call paired with
            // `timeEndPeriod(1)` in `Drop` when it returns TIMERR_NOERROR (0).
            let res = unsafe { windows_sys::Win32::Media::timeBeginPeriod(1) };
            Self { active: res == 0 }
        }
        #[cfg(not(windows))]
        {
            Self { active: false }
        }
    }

    /// Returns `true` if a 1 ms timer period was successfully acquired.
    pub fn is_active(&self) -> bool {
        self.active
    }
}

impl Drop for HighResTimerGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.active {
            // SAFETY: Matches the successful `timeBeginPeriod(1)` call in `acquire()`.
            unsafe {
                windows_sys::Win32::Media::timeEndPeriod(1);
            }
            self.active = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::HighResTimerGuard;

    #[test]
    fn acquire_and_drop_succeeds() {
        let guard = HighResTimerGuard::acquire();
        #[cfg(windows)]
        assert!(guard.is_active());
        drop(guard);
    }
}

//! Keeps the PC awake while a long operation runs.

use std::marker::PhantomData;

use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};

/// RAII guard that stops Windows from going to sleep after user inactivity (disk and CPU activity
/// do not count as "activity"). The display stays on as well, because Modern Standby laptops
/// suspend desktop programs once the screen turns off.
///
/// Windows ties the request to the calling thread, so the guard is `!Send` and must be created on
/// the thread that does the work.
pub struct KeepAwake {
    _not_send: PhantomData<*const ()>,
}

impl KeepAwake {
    /// Requests that the system and display stay on until the returned guard is dropped.
    pub fn activate() -> Self {
        // SAFETY: `SetThreadExecutionState` takes no pointers and only affects this thread's request.
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED);
        }
        Self {
            _not_send: PhantomData,
        }
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        // SAFETY: see `activate`; `ES_CONTINUOUS` alone clears this thread's request.
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_system_awake_only_while_guard_is_alive() {
        let guard = KeepAwake::activate();
        // The API returns the previous state, so setting the same state again reads it back.
        let wanted = ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED;
        // SAFETY: see `KeepAwake::activate`.
        let active = unsafe { SetThreadExecutionState(wanted) };
        assert_eq!(active, wanted);

        drop(guard);
        // SAFETY: see `KeepAwake::activate`.
        let after = unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        assert_eq!(after, ES_CONTINUOUS);
    }
}

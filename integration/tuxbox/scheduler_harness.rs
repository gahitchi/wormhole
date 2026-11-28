// SPDX-License-Identifier: GPL-3.0-only
// Compile with a copy of the exact candidate big_stack.rs and its tests beside this file.
// Windows result and diagnostics stand-ins only; no GPU or PE ABI is exercised.
extern crate self as windows;
pub mod core {
    #[derive(Debug, Copy, Clone, PartialEq, Eq)]
    pub struct HRESULT(pub i32);
    #[derive(Debug, Copy, Clone)]
    pub struct Error(HRESULT);
    impl Error {
        pub fn from_hresult(code: HRESULT) -> Self { Self(code) }
        pub fn code(&self) -> HRESULT { self.0 }
    }
    pub type Result<T> = std::result::Result<T, Error>;
}
#[allow(non_snake_case)]
pub mod Win32 {
    pub mod Foundation {
        pub const E_OUTOFMEMORY: crate::core::HRESULT = crate::core::HRESULT(0x8007000eu32 as i32);
    }
}
mod diagnostics {
    pub fn logging() -> bool { false }
    pub fn log(_: &str) {}
    pub fn log_once(once: &std::sync::Once, f: impl FnOnce() -> String) { once.call_once(|| { let _ = f(); }); }
}
mod title_watchdog {
    pub fn pause() -> impl Drop {
        struct Pause;
        impl Drop for Pause { fn drop(&mut self) {} }
        Pause
    }
}
#[path = "big_stack.rs"]
mod big_stack;

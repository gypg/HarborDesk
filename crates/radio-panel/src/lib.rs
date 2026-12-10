//! `harbor-radio-panel`: a read-only Windows Wi-Fi/Bluetooth list panel.
//!
//! The crate has three layers:
//!
//! * [`model`] - pure state, ordering, error classification and copy.  It
//!   never links a Windows API, so all of its behavior is tested offline.
//! * [`reader`] - one background thread with a Native Wi-Fi client and the
//!   classic Bluetooth enumeration API.  It turns system errors into explicit
//!   outcomes instead of empty lists.
//! * window code - a normal top-level window with a standard frame and a
//!   self-drawn client area.  It runs the message loop of the calling process.
//!
//! The panel only reads: it does not open a connection, enable/disable a
//! radio, pair a device, scan for unpaired devices, or persist identifiers.
//! Wi-Fi reads happen when the window opens or the user clicks refresh.
//! Bluetooth reads happen when that tab opens or the user clicks refresh.  The
//! Bluetooth list is classic Bluetooth only, as the footer says.

#![cfg_attr(not(test), deny(unsafe_op_in_unsafe_fn))]

pub mod model;

#[cfg(windows)]
mod bluetooth;
#[cfg(windows)]
mod reader;
#[cfg(windows)]
mod wifi;
// The control center uses precisely the same device reader and result contract.
#[cfg(windows)]
pub use reader::{RadioWorker, WM_APP_RADIO};
#[cfg(windows)]
mod ui;

pub use model::Page;

/// Show the panel in a normal window and run its message loop on this thread.
///
/// Blocks until the window closes.  Returns an error only when the window
/// class or window cannot be created; a failed radio read is shown in the
/// window as a distinct error card.
#[cfg(windows)]
pub fn run(page: Page) -> Result<(), String> {
    ui::run_page(page)
}

/// Non-Windows builds cannot show the Win32 window.
#[cfg(not(windows))]
pub fn run(_page: Page) -> Result<(), String> {
    Err("radio-panel requires Windows".into())
}

/// Offline self-check.  Exercises normalization, error classification,
/// generation ordering, empty-vs-failure distinction, and timeout handling.
/// It does not open a window and does not call WLAN or Bluetooth.
pub fn self_check() -> Result<(), String> {
    model::self_check()
}

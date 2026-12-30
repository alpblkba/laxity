//! the telemetry wire format, reading a recorded capture, and finding and opening the board's serial port.
//!
//! these sit outside crates/laxity-tui so that the command line reads a capture without linking the viewer.

pub mod telemetry;

mod capture;
mod serial;

pub use capture::{records, Capture};
pub use serial::{find_serial_port, open_serial_port};

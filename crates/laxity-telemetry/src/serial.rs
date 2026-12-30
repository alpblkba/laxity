//! finding the board's serial port among the ones the host lists.

use serialport::{
    DataBits, FlowControl, Parity, SerialPort, SerialPortInfo, SerialPortType, StopBits,
};
use std::{
    env,
    path::{Path, PathBuf},
    time::Duration,
};

/// the board's virtual COM port, resolved the one way this tree resolves it.
///
/// it is public because the console writer in crates/laxity arms a cell over the same port this viewer reads, and a second discovery would be a second thing to keep in step with LAXITY_PORT and LAXITY_STLINK_SN.
pub fn find_serial_port() -> Result<PathBuf, String> {
    if let Some(path) = env::var_os("LAXITY_PORT").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(path));
    }

    let wanted_serial = env::var("LAXITY_STLINK_SN")
        .ok()
        .filter(|value| !value.is_empty());
    let ports = serialport::available_ports()
        .map_err(|error| format!("cannot enumerate serial ports: {error}"))?;
    select_stlink_port(ports, wanted_serial.as_deref())
}

/// open the board's port at 921600 8N1, or the virtual board's pseudo terminal, which has no rate.
///
/// macOS refuses to set one there, and serialport skips the call when the rate is 0. pseudo terminals are named /dev/ttysNNN on macOS, and elsewhere they take any rate, so only that name is looked for.
pub fn open_serial_port(path: &Path, timeout: Duration) -> serialport::Result<Box<dyn SerialPort>> {
    let device = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let is_pseudo_terminal = device.to_string_lossy().starts_with("/dev/ttys");
    let rate = if is_pseudo_terminal { 0 } else { 921_600 };
    serialport::new(path.to_string_lossy(), rate)
        .data_bits(DataBits::Eight)
        .parity(Parity::None)
        .stop_bits(StopBits::One)
        .flow_control(FlowControl::None)
        .timeout(timeout)
        .open()
}

pub(crate) fn select_stlink_port(
    ports: Vec<SerialPortInfo>,
    wanted_serial: Option<&str>,
) -> Result<PathBuf, String> {
    let mut candidates: Vec<_> = ports
        .into_iter()
        .filter_map(|port| {
            if !port.port_name.starts_with("/dev/cu.") {
                return None;
            }
            let SerialPortType::UsbPort(usb) = port.port_type else {
                return None;
            };
            if !usb.product.as_deref().is_some_and(is_stlink_label) {
                return None;
            }
            if wanted_serial.is_some_and(|wanted| usb.serial_number.as_deref() != Some(wanted)) {
                return None;
            }
            Some((PathBuf::from(port.port_name), usb.serial_number))
        })
        .collect();
    candidates.sort_by(|left, right| left.0.cmp(&right.0));

    match candidates.as_slice() {
        [(path, _)] => Ok(path.clone()),
        [] => match wanted_serial {
            Some(serial) => Err(format!(
                "no ST-LINK virtual COM port matched LAXITY_STLINK_SN={serial}; use --serial PATH or LAXITY_PORT"
            )),
            None => Err(
                "no ST-LINK virtual COM port found; use --serial PATH or LAXITY_PORT".to_string(),
            ),
        },
        _ => Err(format!(
            "{} ST-LINK virtual COM ports found; set LAXITY_STLINK_SN or use --serial PATH: {}",
            candidates.len(),
            candidates
                .iter()
                .map(|(path, serial)| format!(
                    "{}={}",
                    serial.as_deref().unwrap_or("unknown"),
                    path.display()
                ))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

pub(crate) fn is_stlink_label(value: &str) -> bool {
    value
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase()
        .contains("stlink")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usb_port(path: &str, product: &str, serial: &str) -> SerialPortInfo {
        SerialPortInfo {
            port_name: path.to_string(),
            port_type: SerialPortType::UsbPort(serialport::UsbPortInfo {
                vid: 0x0483,
                pid: 0x3754,
                serial_number: Some(serial.to_string()),
                manufacturer: Some("STMicroelectronics".to_string()),
                product: Some(product.to_string()),
            }),
        }
    }

    #[test]
    fn serial_selection_ignores_unrelated_modems_and_honors_stlink_serial() {
        let unrelated = usb_port("/dev/cu.usbmodem-other", "unrelated device", "OTHER");
        let first = usb_port("/dev/cu.usbmodem-a", "STM32 STLink", "AAA");
        let second = usb_port("/dev/cu.usbmodem-b", "ST-LINK V3", "BBB");

        assert_eq!(
            select_stlink_port(vec![unrelated.clone(), first.clone()], None).unwrap(),
            PathBuf::from("/dev/cu.usbmodem-a")
        );
        assert!(select_stlink_port(vec![first.clone(), second.clone()], None).is_err());
        assert_eq!(
            select_stlink_port(vec![first, second], Some("BBB")).unwrap(),
            PathBuf::from("/dev/cu.usbmodem-b")
        );
        assert!(select_stlink_port(vec![unrelated], Some("missing")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_pseudo_terminal_opens_and_carries_bytes() {
        use std::io::{Read, Write};
        let (mut master, slave) = serialport::TTYPort::pair().unwrap();
        let path = PathBuf::from(slave.name().unwrap());
        // the pair holds its own end exclusively, so it is let go before the port is opened by name.
        drop(slave);

        let mut port = open_serial_port(&path, Duration::from_secs(1)).unwrap();
        master.write_all(b"LX").unwrap();
        let mut got = [0; 2];
        port.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"LX");
    }

    #[test]
    fn serial_selection_uses_only_callout_devices() {
        let tty = usb_port("/dev/tty.usbmodem-a", "STLINK", "AAA");
        let callout = usb_port("/dev/cu.usbmodem-a", "STLINK", "AAA");

        assert_eq!(
            select_stlink_port(vec![tty, callout], None).unwrap(),
            PathBuf::from("/dev/cu.usbmodem-a")
        );
    }
}

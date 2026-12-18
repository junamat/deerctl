//! Minimal hidraw transport for the DrunkDeer vendor interface (report ID 0x04).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

pub const VENDOR_ID: &str = "0000352D";
pub const REPORT_ID: u8 = 0x04;
pub const PAYLOAD: usize = 63;

pub struct Device {
    pub path: PathBuf,
    pub name: String,
    file: File,
    rx: Receiver<Vec<u8>>,
}

/// Find the hidraw node of a DrunkDeer keyboard that exposes the vendor report (ID 4).
pub fn find() -> Option<(PathBuf, String)> {
    let mut entries: Vec<_> = fs::read_dir("/sys/class/hidraw").ok()?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let dev = e.path().join("device");
        let Ok(uevent) = fs::read_to_string(dev.join("uevent")) else { continue };
        if !uevent.lines().any(|l| l.starts_with("HID_ID=") && l.to_uppercase().contains(VENDOR_ID)) {
            continue;
        }
        let Ok(desc) = fs::read(dev.join("report_descriptor")) else { continue };
        let has_vendor_page = desc.windows(3).any(|w| w == [0x06, 0x00, 0xff]);
        let has_report4 = desc.windows(2).any(|w| w == [0x85, REPORT_ID]);
        if has_vendor_page && has_report4 {
            let name = uevent
                .lines()
                .find_map(|l| l.strip_prefix("HID_NAME="))
                .unwrap_or("DrunkDeer")
                .to_string();
            return Some((PathBuf::from("/dev").join(e.file_name()), name));
        }
    }
    None
}

impl Device {
    pub fn open() -> io::Result<Device> {
        let (path, name) = find().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "no DrunkDeer keyboard with vendor interface found")
        })?;
        let file = OpenOptions::new().read(true).write(true).open(&path)?;
        let mut reader = file.try_clone()?;
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut buf = [0u8; 64];
            loop {
                match reader.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                    _ => break,
                }
            }
        });
        Ok(Device { path, name, file, rx })
    }

    fn drain(&self) {
        while self.rx.try_recv().is_ok() {}
    }

    pub fn write(&mut self, payload: &[u8]) -> io::Result<()> {
        let mut report = [0u8; PAYLOAD + 1];
        report[0] = REPORT_ID;
        let n = payload.len().min(PAYLOAD);
        report[1..1 + n].copy_from_slice(&payload[..n]);
        self.file.write_all(&report)
    }

    /// Next vendor input report (report ID stripped), or None on timeout.
    #[allow(dead_code)]
    pub fn recv(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(r) if r.first() == Some(&REPORT_ID) => return Ok(Some(r[1..].to_vec())),
                Ok(_) => continue,
                Err(RecvTimeoutError::Timeout) => return Ok(None),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::new(io::ErrorKind::BrokenPipe, "keyboard disconnected"))
                }
            }
        }
    }

    /// Send a packet and wait for an input report (report ID stripped) that satisfies `is_ack`.
    pub fn transact(
        &mut self,
        payload: &[u8],
        timeout: Duration,
        is_ack: impl Fn(&[u8]) -> bool,
    ) -> io::Result<Option<Vec<u8>>> {
        self.drain();
        self.write(payload)?;
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            match self.rx.recv_timeout(left) {
                Ok(r) if r.first() == Some(&REPORT_ID) && is_ack(&r[1..]) => return Ok(Some(r[1..].to_vec())),
                Ok(_) => continue,
                Err(RecvTimeoutError::Timeout) => return Ok(None),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::new(io::ErrorKind::BrokenPipe, "keyboard disconnected"))
                }
            }
        }
    }
}

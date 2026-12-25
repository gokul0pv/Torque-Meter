//! The link to the meter: a background thread that keeps COM9 (or the meter found by its FTDI serial
//! number) open at 19200 8N2, cuts the bytes into lines and sends them to the window. The meter takes
//! no commands, so nothing is ever written to it. A demo meter produces the same lines without one.

use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};

pub const BAUD: u32 = 19_200;
pub const FRAMING: &str = "19200 8N2";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tone {
    Ok,
    Wait,
    Bad,
    Demo,
}

pub enum Event {
    /// connection state changed: tone, short text, the port in use and its USB serial number
    State { tone: Tone, text: String, port: String, serial: Option<String> },
    /// one line from the meter (CR/LF removed), with the bytes as received
    Line { wall: DateTime<Local>, at: Instant, text: String, bytes: Vec<u8> },
}

/// A torque in the meter's unit that the window changes while the demo meter runs.
#[derive(Clone)]
pub struct Centre(Arc<AtomicU64>);

impl Centre {
    pub fn new(v: f64) -> Centre {
        Centre(Arc::new(AtomicU64::new(v.to_bits())))
    }
    pub fn set(&self, v: f64) {
        self.0.store(v.to_bits(), Ordering::Relaxed);
    }
    pub fn get(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::Relaxed))
    }
}

#[derive(Clone)]
pub struct LinkConfig {
    pub port: String,
    pub auto_find: bool,
    /// USB serial number of the meter's FTDI chip, learnt the first time it opens
    pub serial: String,
    pub demo: bool,
    /// where the demo meter's peaks sit: the set torque of the screwdriver whose turn it is
    pub demo_centre: Centre,
}

pub struct Link {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Link {
    pub fn start(cfg: LinkConfig, tx: Sender<Event>) -> Link {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let handle = std::thread::Builder::new()
            .name("meter".into())
            .spawn(move || if cfg.demo { let c = cfg.demo_centre; demo(flag, tx, c) } else { serial_loop(cfg, flag, tx) })
            .ok();
        Link { stop, handle }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[derive(Clone)]
pub struct PortInfo {
    pub name: String,
    pub text: String,
    pub serial: Option<String>,
}

pub fn list_ports() -> Vec<PortInfo> {
    let mut out: Vec<PortInfo> = serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .map(|p| match p.port_type {
            serialport::SerialPortType::UsbPort(u) => {
                let ftdi = u.vid == 0x0403;
                let maker = u.manufacturer.clone().unwrap_or_else(|| if ftdi { "FTDI".into() } else { "USB".into() });
                let sn = u.serial_number.clone().unwrap_or_default();
                PortInfo {
                    text: format!("{} · {} {}", p.port_name, maker, sn).trim().to_string(),
                    name: p.port_name,
                    serial: u.serial_number,
                }
            }
            _ => PortInfo { text: p.port_name.clone(), name: p.port_name, serial: None },
        })
        .collect();
    out.sort_by_key(|p| p.name.trim_start_matches("COM").parse::<u32>().unwrap_or(999));
    out
}

/// The port to open: the one with the remembered USB serial number when auto-find is on (the COM
/// number changes when the cable moves to another USB socket), else the named port.
const NO_PORT: &str = "No COM port · pick one on the Torque Meter tab";

fn choose(cfg: &LinkConfig) -> (String, Option<String>) {
    let ports = list_ports();
    if cfg.auto_find && !cfg.serial.is_empty() {
        if let Some(p) = ports.iter().find(|p| p.serial.as_deref() == Some(cfg.serial.as_str())) {
            return (p.name.clone(), p.serial.clone());
        }
    }
    let serial = ports.iter().find(|p| p.name.eq_ignore_ascii_case(&cfg.port)).and_then(|p| p.serial.clone());
    (cfg.port.clone(), serial)
}

fn sleep_unless(stop: &AtomicBool, d: Duration) {
    let end = Instant::now() + d;
    while Instant::now() < end && !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn serial_loop(cfg: LinkConfig, stop: Arc<AtomicBool>, tx: Sender<Event>) {
    let mut last_error = String::new();
    while !stop.load(Ordering::SeqCst) {
        let (name, serial) = choose(&cfg);
        if name.trim().is_empty() {
            if last_error != NO_PORT {
                let _ = tx.send(Event::State { tone: Tone::Bad, text: NO_PORT.into(), port: String::new(), serial: None });
                last_error = NO_PORT.into();
            }
            sleep_unless(&stop, Duration::from_secs(2));
            continue;
        }
        let opened = serialport::new(&name, BAUD)
            .data_bits(serialport::DataBits::Eight)
            .parity(serialport::Parity::None)
            .stop_bits(serialport::StopBits::Two)
            .flow_control(serialport::FlowControl::None)
            .timeout(Duration::from_millis(40))
            .open();
        let mut port = match opened {
            Ok(p) => p,
            Err(e) => {
                let text = match e.kind() {
                    serialport::ErrorKind::NoDevice => format!("{} not found · meter unplugged?", name),
                    serialport::ErrorKind::Io(std::io::ErrorKind::NotFound) => format!("{} not found · meter unplugged?", name),
                    serialport::ErrorKind::Io(std::io::ErrorKind::PermissionDenied) => format!("{} is in use by another program", name),
                    _ if e.to_string().to_ascii_lowercase().contains("access") => format!("{} is in use by another program", name),
                    _ => format!("{}: {}", name, e),
                };
                if text != last_error {
                    let _ = tx.send(Event::State { tone: Tone::Bad, text: text.clone(), port: name.clone(), serial: None });
                    last_error = text;
                }
                sleep_unless(&stop, Duration::from_secs(2));
                continue;
            }
        };
        let _ = port.write_data_terminal_ready(true);
        let _ = port.write_request_to_send(true);
        last_error.clear();
        let _ = tx.send(Event::State {
            tone: Tone::Ok,
            text: format!("{} · {}", name, FRAMING),
            port: name.clone(),
            serial: serial.clone(),
        });

        let mut buf = [0u8; 4096];
        let mut line: Vec<u8> = Vec::new();
        let mut line_start = Instant::now();
        let mut last_byte = Instant::now();
        let mut line_wall = Local::now();
        let failure = loop {
            if stop.load(Ordering::SeqCst) {
                break None;
            }
            match port.read(&mut buf) {
                Ok(0) => {}
                Ok(n) => {
                    let now = Instant::now();
                    for &b in &buf[..n] {
                        if b == b'\r' || b == b'\n' {
                            if !line.is_empty() {
                                send_line(&tx, &mut line, line_wall, line_start);
                            }
                            continue;
                        }
                        if line.is_empty() {
                            line_start = now;
                            line_wall = Local::now();
                        }
                        line.push(b);
                        if line.len() > 512 {
                            send_line(&tx, &mut line, line_wall, line_start);
                        }
                    }
                    last_byte = now;
                }
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(e) => break Some(e.to_string()),
            }
            // a line with no CR/LF after it: hand it over once the meter goes quiet
            if !line.is_empty() && last_byte.elapsed() > Duration::from_millis(150) {
                send_line(&tx, &mut line, line_wall, line_start);
            }
        };
        drop(port);
        if let Some(e) = failure {
            let _ = tx.send(Event::State { tone: Tone::Bad, text: format!("{} lost: {}", name, e), port: name.clone(), serial: None });
            sleep_unless(&stop, Duration::from_secs(1));
        }
    }
}

fn send_line(tx: &Sender<Event>, line: &mut Vec<u8>, wall: DateTime<Local>, at: Instant) {
    let bytes = std::mem::take(line);
    let text = String::from_utf8_lossy(&bytes).to_string();
    let _ = tx.send(Event::Line { wall, at, text, bytes });
}

// ---------------------------------------------------------------- demo meter

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn gauss(&mut self) -> f64 {
        (0..6).map(|_| self.next()).sum::<f64>() - 3.0
    }
}

/// A pretend KTM-150 sending the real frame layout: a CW peak every ~3 s around `centre`, now and
/// then a CCW (loosening) peak, a short MEM/OUTPUT dump and a C-mode burst (all must be ignored).
fn demo(stop: Arc<AtomicBool>, tx: Sender<Event>, centre: Centre) {
    let _ = tx.send(Event::State { tone: Tone::Demo, text: "Demo meter · no hardware".into(), port: "DEMO".into(), serial: None });
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ Local::now().timestamp_millis() as u64);
    let send = |text: String| {
        let _ = tx.send(Event::Line { wall: Local::now(), at: Instant::now(), bytes: text.as_bytes().to_vec(), text });
    };
    let mut n = 0u32;
    sleep_unless(&stop, Duration::from_millis(1200));
    while !stop.load(Ordering::SeqCst) {
        n += 1;
        let centre = centre.get();
        if n % 11 == 0 {
            send(crate::frame::encode(None, -(centre * 0.6 + rng.gauss() * 0.3)));
        } else if n % 23 == 0 {
            for k in 1..=8u32 {
                send(crate::frame::encode(Some(k), centre + rng.gauss() * 0.3));
                std::thread::sleep(Duration::from_millis(16));
            }
        } else if n % 29 == 0 {
            for i in 0..40 {
                send(crate::frame::encode(None, centre * i as f64 / 40.0));
                std::thread::sleep(Duration::from_millis(6));
            }
        } else {
            let spread = if rng.next() < 0.08 { 1.4 } else { 0.0 };
            send(crate::frame::encode(None, centre + rng.gauss() * centre * 0.025 + spread));
        }
        sleep_unless(&stop, Duration::from_millis(2600 + (rng.next() * 900.0) as u64));
    }
}

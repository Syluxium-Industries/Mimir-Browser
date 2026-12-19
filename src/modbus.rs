// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use egui::RichText;

use crate::checksum;

pub const FUNCTIONS: [(u8, &str); 8] = [
    (1, "01 Read Coils"),
    (2, "02 Read Discrete Inputs"),
    (3, "03 Read Holding Registers"),
    (4, "04 Read Input Registers"),
    (5, "05 Write Single Coil"),
    (6, "06 Write Single Register"),
    (15, "15 Write Multiple Coils"),
    (16, "16 Write Multiple Registers"),
];

fn function_name(code: u8) -> &'static str {
    FUNCTIONS.iter().find(|(known, _)| *known == code).map(|(_, name)| *name).unwrap_or("Unknown function")
}

fn exception_text(code: u8) -> &'static str {
    match code {
        1 => "illegal function",
        2 => "illegal data address",
        3 => "illegal data value",
        4 => "server device failure",
        5 => "acknowledge (still working)",
        6 => "server device busy",
        8 => "memory parity error",
        10 => "gateway path unavailable",
        11 => "gateway target did not respond",
        _ => "unknown exception",
    }
}

pub fn crc(data: &[u8]) -> [u8; 2] {
    let index = checksum::find("CRC-16/MODBUS").unwrap_or(0);
    let bytes = checksum::compute(index, data, checksum::Order::Little);
    [bytes[0], bytes[1]]
}

pub fn parse_values(text: &str) -> Result<Vec<u16>, String> {
    let mut values = Vec::new();
    for token in text.split([',', ' ', ';']).map(str::trim).filter(|token| !token.is_empty()) {
        let value = if let Some(hex) = token.strip_prefix("0x").or_else(|| token.strip_prefix("0X")) {
            u16::from_str_radix(hex, 16).map_err(|_| format!("\u{201c}{token}\u{201d} is not a valid number."))?
        } else if let Ok(signed) = token.parse::<i32>() {
            if !(-32768..=65535).contains(&signed) {
                return Err(format!("{token} does not fit in 16 bits."));
            }
            signed as u16
        } else {
            match token.to_ascii_lowercase().as_str() {
                "on" | "true" => 1,
                "off" | "false" => 0,
                _ => return Err(format!("\u{201c}{token}\u{201d} is not a valid number.")),
            }
        };
        values.push(value);
    }
    Ok(values)
}

pub fn build_pdu(function: u8, address: u16, count: u16, values: &[u16]) -> Result<Vec<u8>, String> {
    let mut pdu = vec![function];
    pdu.extend_from_slice(&address.to_be_bytes());
    match function {
        1..=4 => {
            let limit = if function <= 2 { 2000 } else { 125 };
            if count == 0 || count > limit {
                return Err(format!("Count must be between 1 and {limit}."));
            }
            pdu.extend_from_slice(&count.to_be_bytes());
        },
        5 => {
            let on = *values.first().ok_or("Enter 1 or 0 as the value.")? != 0;
            pdu.extend_from_slice(if on { &[0xFF, 0x00] } else { &[0x00, 0x00] });
        },
        6 => {
            let value = *values.first().ok_or("Enter the value to write.")?;
            pdu.extend_from_slice(&value.to_be_bytes());
        },
        15 => {
            if values.is_empty() || values.len() > 1968 {
                return Err("Enter between 1 and 1968 coil values (1 or 0).".into());
            }
            pdu.extend_from_slice(&(values.len() as u16).to_be_bytes());
            let mut bytes = vec![0u8; values.len().div_ceil(8)];
            for (index, value) in values.iter().enumerate() {
                if *value != 0 {
                    bytes[index / 8] |= 1 << (index % 8);
                }
            }
            pdu.push(bytes.len() as u8);
            pdu.extend(bytes);
        },
        16 => {
            if values.is_empty() || values.len() > 123 {
                return Err("Enter between 1 and 123 register values.".into());
            }
            pdu.extend_from_slice(&(values.len() as u16).to_be_bytes());
            pdu.push((values.len() * 2) as u8);
            for value in values {
                pdu.extend_from_slice(&value.to_be_bytes());
            }
        },
        _ => return Err("Unsupported function.".into()),
    }
    Ok(pdu)
}

pub fn rtu_frame(unit: u8, pdu: &[u8]) -> Vec<u8> {
    let mut frame = vec![unit];
    frame.extend_from_slice(pdu);
    let crc = crc(&frame);
    frame.extend_from_slice(&crc);
    frame
}

pub fn rtu_length(buffer: &[u8]) -> Option<usize> {
    let function = *buffer.get(1)?;
    if function & 0x80 != 0 {
        return Some(5);
    }
    match function {
        1..=4 => buffer.get(2).map(|count| 5 + *count as usize),
        5 | 6 | 15 | 16 => Some(8),
        _ => Some(5),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub address: u16,
    pub value: u16,
    pub bit: bool,
}

pub fn parse_response(function: u8, address: u16, count: u16, pdu: &[u8]) -> Result<(Vec<Row>, String), String> {
    let Some(&code) = pdu.first() else {
        return Err("Empty response.".into());
    };
    if code == function | 0x80 {
        let exception = pdu.get(1).copied().unwrap_or(0);
        return Err(format!("Exception {exception:02}: {}", exception_text(exception)));
    }
    if code != function {
        return Err(format!("Unexpected function {code} in the response."));
    }
    match function {
        1 | 2 => {
            let bytes = pdu.get(1..).ok_or("Short response.")?;
            let declared = *bytes.first().ok_or("Short response.")? as usize;
            let data = bytes.get(1..1 + declared).ok_or("Short response.")?;
            let rows = (0..count as usize)
                .filter(|index| index / 8 < data.len())
                .map(|index| Row { address: address.wrapping_add(index as u16), value: ((data[index / 8] >> (index % 8)) & 1) as u16, bit: true })
                .collect();
            Ok((rows, String::new()))
        },
        3 | 4 => {
            let declared = *pdu.get(1).ok_or("Short response.")? as usize;
            let data = pdu.get(2..2 + declared).ok_or("Short response.")?;
            let rows = data.chunks_exact(2).enumerate().map(|(index, pair)| Row { address: address.wrapping_add(index as u16), value: u16::from_be_bytes([pair[0], pair[1]]), bit: false }).collect();
            Ok((rows, String::new()))
        },
        5 | 6 => {
            let value = pdu.get(3..5).map(|pair| u16::from_be_bytes([pair[0], pair[1]])).ok_or("Short response.")?;
            Ok((Vec::new(), format!("Wrote {} to {address}.", if function == 5 { if value != 0 { "ON".to_string() } else { "OFF".to_string() } } else { value.to_string() })))
        },
        15 | 16 => {
            let written = pdu.get(3..5).map(|pair| u16::from_be_bytes([pair[0], pair[1]])).ok_or("Short response.")?;
            Ok((Vec::new(), format!("Wrote {written} values starting at {address}.")))
        },
        _ => Err("Unsupported function.".into()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Rtu,
    Tcp,
}

struct Pending {
    started: Instant,
    function: u8,
    address: u16,
    count: u16,
    unit: u8,
    buffer: Vec<u8>,
}

struct TcpJob {
    host: String,
    port: u16,
    adu: Vec<u8>,
    timeout: Duration,
}

struct TcpWorker {
    jobs: mpsc::Sender<TcpJob>,
    results: mpsc::Receiver<Result<Vec<u8>, String>>,
}

fn tcp_worker() -> TcpWorker {
    let (jobs, job_rx) = mpsc::channel::<TcpJob>();
    let (result_tx, results) = mpsc::channel();
    let _ = std::thread::Builder::new().name("mimir-modbus-tcp".into()).spawn(move || {
        let mut stream: Option<(String, u16, TcpStream)> = None;
        while let Ok(job) = job_rx.recv() {
            let result = (|| -> Result<Vec<u8>, String> {
                if stream.as_ref().is_none_or(|(host, port, _)| *host != job.host || *port != job.port) {
                    use std::net::ToSocketAddrs;
                    let address = (job.host.as_str(), job.port).to_socket_addrs().map_err(|error| error.to_string())?.next().ok_or("Unknown host.")?;
                    let connected = TcpStream::connect_timeout(&address, job.timeout).map_err(|error| format!("Could not connect: {error}"))?;
                    let _ = connected.set_nodelay(true);
                    stream = Some((job.host.clone(), job.port, connected));
                }
                let (_, _, socket) = stream.as_mut().ok_or("Not connected.")?;
                socket.set_read_timeout(Some(job.timeout)).map_err(|error| error.to_string())?;
                socket.write_all(&job.adu).map_err(|error| error.to_string())?;
                let mut header = [0u8; 7];
                socket.read_exact(&mut header).map_err(|error| if error.kind() == std::io::ErrorKind::WouldBlock || error.kind() == std::io::ErrorKind::TimedOut { "No response in time.".to_string() } else { error.to_string() })?;
                let length = u16::from_be_bytes([header[4], header[5]]) as usize;
                if !(2..=260).contains(&length) {
                    return Err("The response header is not Modbus TCP.".into());
                }
                let mut pdu = vec![0u8; length - 1];
                socket.read_exact(&mut pdu).map_err(|error| error.to_string())?;
                if header[0..2] != job.adu[0..2] {
                    return Err("The response belongs to another request.".into());
                }
                Ok(pdu)
            })();
            if result.is_err() {
                stream = None;
            }
            if result_tx.send(result).is_err() {
                return;
            }
            crate::remote::wake();
        }
    });
    TcpWorker { jobs, results }
}

pub struct Modbus {
    pub mode: Mode,
    pub host: String,
    pub port: u16,
    pub unit: u8,
    pub function: u8,
    pub address: u16,
    pub count: u16,
    pub values: String,
    pub poll: bool,
    pub poll_ms: u64,
    pub timeout_ms: u64,
    pub status: String,
    pub rows: Vec<Row>,
    pub requests: u64,
    pub errors: u64,
    pending: Option<Pending>,
    last_sent: Option<Instant>,
    transaction: u16,
    worker: Option<TcpWorker>,
    tcp_busy: Option<(Instant, u8, u16, u16)>,
    send_now: bool,
}

impl Default for Modbus {
    fn default() -> Self {
        Self {
            mode: Mode::Rtu,
            host: "127.0.0.1".into(),
            port: 502,
            unit: 1,
            function: 3,
            address: 0,
            count: 10,
            values: String::new(),
            poll: false,
            poll_ms: 1000,
            timeout_ms: 1000,
            status: String::new(),
            rows: Vec::new(),
            requests: 0,
            errors: 0,
            pending: None,
            last_sent: None,
            transaction: 0,
            worker: None,
            tcp_busy: None,
            send_now: false,
        }
    }
}

impl Modbus {
    pub fn request(&mut self) {
        self.send_now = true;
    }

    fn finish(&mut self, result: Result<(Vec<Row>, String), String>, started: Instant) {
        let millis = started.elapsed().as_secs_f64() * 1000.0;
        match result {
            Ok((rows, text)) => {
                if !rows.is_empty() || matches!(self.function, 1..=4) {
                    self.rows = rows;
                }
                self.status = if text.is_empty() { format!("Response in {millis:.0} ms.") } else { format!("{text} Response in {millis:.0} ms.") };
            },
            Err(error) => {
                self.errors += 1;
                self.status = error;
            },
        }
    }

    pub fn receive(&mut self, bytes: &[u8]) {
        let Some(pending) = self.pending.as_mut() else {
            return;
        };
        pending.buffer.extend_from_slice(bytes);
        while !pending.buffer.is_empty() && pending.buffer[0] != pending.unit {
            pending.buffer.remove(0);
        }
        let Some(length) = rtu_length(&pending.buffer) else {
            return;
        };
        if pending.buffer.len() < length {
            return;
        }
        let frame = pending.buffer[..length].to_vec();
        let pending = self.pending.take().unwrap_or_else(|| unreachable!());
        let body = &frame[..length - 2];
        let result = if crc(body) != frame[length - 2..] {
            Err("CRC error in the response.".to_string())
        } else {
            parse_response(pending.function, pending.address, pending.count, &body[1..])
        };
        self.finish(result, pending.started);
    }

    pub fn tick(&mut self, serial_open: bool) -> Option<Vec<u8>> {
        if let Some(pending) = &self.pending {
            if pending.started.elapsed() >= Duration::from_millis(self.timeout_ms) {
                self.pending = None;
                self.errors += 1;
                self.status = format!("No response within {} ms.", self.timeout_ms);
            }
        }
        if let Some(worker) = &self.worker {
            if let Ok(result) = worker.results.try_recv() {
                if let Some((started, function, address, count)) = self.tcp_busy.take() {
                    let parsed = result.and_then(|pdu| parse_response(function, address, count, &pdu));
                    self.finish(parsed, started);
                }
            }
        }
        let due = self.send_now || (self.poll && self.last_sent.is_none_or(|last| last.elapsed() >= Duration::from_millis(self.poll_ms.max(50))));
        if !due || self.pending.is_some() || self.tcp_busy.is_some() {
            return None;
        }
        self.send_now = false;
        self.last_sent = Some(Instant::now());
        let values = match parse_values(&self.values) {
            Ok(values) => values,
            Err(error) => {
                self.status = error;
                self.poll = false;
                return None;
            },
        };
        let pdu = match build_pdu(self.function, self.address, self.count, &values) {
            Ok(pdu) => pdu,
            Err(error) => {
                self.status = error;
                self.poll = false;
                return None;
            },
        };
        let count = if matches!(self.function, 15 | 16) { values.len() as u16 } else { self.count };
        self.requests += 1;
        match self.mode {
            Mode::Rtu => {
                if !serial_open {
                    self.status = "RTU needs an open serial connection in this tab.".into();
                    self.poll = false;
                    return None;
                }
                self.pending = Some(Pending { started: Instant::now(), function: self.function, address: self.address, count, unit: self.unit, buffer: Vec::new() });
                self.status = format!("{} sent, waiting...", function_name(self.function));
                Some(rtu_frame(self.unit, &pdu))
            },
            Mode::Tcp => {
                self.transaction = self.transaction.wrapping_add(1);
                let mut adu = Vec::with_capacity(pdu.len() + 7);
                adu.extend_from_slice(&self.transaction.to_be_bytes());
                adu.extend_from_slice(&[0, 0]);
                adu.extend_from_slice(&((pdu.len() + 1) as u16).to_be_bytes());
                adu.push(self.unit);
                adu.extend_from_slice(&pdu);
                let worker = self.worker.get_or_insert_with(tcp_worker);
                let job = TcpJob { host: self.host.trim().to_string(), port: self.port, adu, timeout: Duration::from_millis(self.timeout_ms) };
                if worker.jobs.send(job).is_ok() {
                    self.tcp_busy = Some((Instant::now(), self.function, self.address, count));
                    self.status = format!("{} sent to {}:{}, waiting...", function_name(self.function), self.host.trim(), self.port);
                }
                None
            },
        }
    }

    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.tcp_busy.is_some() || self.poll
    }

    pub fn show(&mut self, ui: &mut egui::Ui, serial: bool) {
        ui.horizontal(|ui| {
            ui.label("Transport");
            ui.selectable_value(&mut self.mode, Mode::Rtu, "RTU (this port)").on_hover_text(if serial { "Modbus RTU over this serial port" } else { "RTU works over a serial connection" });
            ui.selectable_value(&mut self.mode, Mode::Tcp, "TCP");
        });
        egui::Grid::new(egui::Id::unique("mimir-modbus-form")).num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            if self.mode == Mode::Tcp {
                ui.label("Server");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.host).desired_width(120.0));
                    ui.add(egui::DragValue::new(&mut self.port).range(1..=65535));
                });
                ui.end_row();
            }
            ui.label("Unit ID");
            ui.add(egui::DragValue::new(&mut self.unit).range(0..=247));
            ui.end_row();
            ui.label("Function");
            egui::ComboBox::from_id_salt("mimir-modbus-function").selected_text(function_name(self.function)).width(200.0).show_ui(ui, |ui| {
                for (code, name) in FUNCTIONS {
                    ui.selectable_value(&mut self.function, code, name);
                }
            });
            ui.end_row();
            ui.label("Address");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut self.address).range(0..=65535));
                ui.label(RichText::new(format!("0x{:04X}", self.address)).small().weak());
            });
            ui.end_row();
            if matches!(self.function, 1..=4) {
                ui.label("Count");
                ui.add(egui::DragValue::new(&mut self.count).range(1..=2000));
                ui.end_row();
            } else {
                ui.label("Values");
                ui.add(egui::TextEdit::singleline(&mut self.values).hint_text(if matches!(self.function, 5 | 15) { "1, 0, 1" } else { "100, 0x1F, -5" }).desired_width(180.0));
                ui.end_row();
            }
            ui.label("Timeout");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut self.timeout_ms).range(50..=30_000).suffix(" ms"));
            });
            ui.end_row();
        });
        ui.horizontal(|ui| {
            if ui.add_enabled(self.pending.is_none() && self.tcp_busy.is_none(), egui::Button::new("Send")).clicked() {
                self.request();
            }
            ui.checkbox(&mut self.poll, "Repeat every");
            ui.add(egui::DragValue::new(&mut self.poll_ms).range(50..=600_000).suffix(" ms"));
        });
        if !self.status.is_empty() {
            ui.label(RichText::new(&self.status).small());
        }
        ui.label(RichText::new(format!("{} requests, {} failed", self.requests, self.errors)).small().weak());
        if !self.rows.is_empty() {
            ui.add_space(4.0);
            egui::ScrollArea::vertical().id_salt("mimir-modbus-rows").max_height(260.0).show(ui, |ui| {
                egui::Grid::new(egui::Id::unique("mimir-modbus-table")).striped(true).num_columns(4).show(ui, |ui| {
                    ui.label(RichText::new("Address").strong());
                    ui.label(RichText::new("Value").strong());
                    ui.label(RichText::new("Hex").strong());
                    ui.label(RichText::new("Signed / bits").strong());
                    ui.end_row();
                    for row in &self.rows {
                        ui.monospace(format!("{}", row.address));
                        if row.bit {
                            ui.monospace(if row.value != 0 { "1 ON" } else { "0 OFF" });
                            ui.label("");
                            ui.label("");
                        } else {
                            ui.monospace(format!("{}", row.value));
                            ui.monospace(format!("0x{:04X}", row.value));
                            ui.monospace(format!("{} {:016b}", row.value as i16, row.value));
                        }
                        ui.end_row();
                    }
                });
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames() {
        let pdu = build_pdu(3, 0, 10, &[]).unwrap();
        assert_eq!(rtu_frame(1, &pdu), vec![0x01, 0x03, 0x00, 0x00, 0x00, 0x0A, 0xC5, 0xCD]);
        let response = [0x01, 0x03, 0x04, 0x00, 0x2A, 0xFF, 0xFF];
        let (rows, _) = parse_response(3, 100, 2, &response[1..]).unwrap();
        assert_eq!(rows[0], Row { address: 100, value: 42, bit: false });
        assert_eq!(rows[1].value, 0xFFFF);
        assert_eq!(rtu_length(&[0x01, 0x83]), Some(5));
        assert!(parse_response(3, 0, 1, &[0x83, 0x02]).unwrap_err().contains("illegal data address"));
        let pdu = build_pdu(15, 19, 0, &[1, 0, 1, 1, 0, 0, 1, 1, 1, 0]).unwrap();
        assert_eq!(pdu, vec![15, 0, 19, 0, 10, 2, 0xCD, 0x01]);
        let (rows, _) = parse_response(1, 0, 10, &[1, 2, 0xCD, 0x01]).unwrap();
        assert_eq!(rows.iter().map(|row| row.value).collect::<Vec<_>>(), vec![1, 0, 1, 1, 0, 0, 1, 1, 1, 0]);
        assert_eq!(parse_values("1, 0x10, -1").unwrap(), vec![1, 16, 0xFFFF]);
    }
}

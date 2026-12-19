// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::RichText;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    TcpClient,
    TcpServer,
    Udp,
    HttpPost,
    HttpGet,
}

impl Mode {
    const ALL: [Mode; 5] = [Mode::TcpClient, Mode::TcpServer, Mode::Udp, Mode::HttpPost, Mode::HttpGet];

    fn label(self) -> &'static str {
        match self {
            Mode::TcpClient => "TCP client",
            Mode::TcpServer => "TCP server",
            Mode::Udp => "UDP",
            Mode::HttpPost => "HTTP POST",
            Mode::HttpGet => "HTTP GET",
        }
    }
}

pub enum Note {
    Data(Vec<u8>),
    Status(String),
}

pub struct Running {
    to_net: mpsc::Sender<Vec<u8>>,
    from_net: mpsc::Receiver<Note>,
    stop: Arc<AtomicBool>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

pub struct Bridge {
    pub mode: Mode,
    pub host: String,
    pub port: u16,
    pub local_port: u16,
    pub url: String,
    pub public: bool,
    pub running: Option<Running>,
    pub status: String,
    pub to_net: u64,
    pub from_net: u64,
}

impl Default for Bridge {
    fn default() -> Self {
        Self {
            mode: Mode::TcpServer,
            host: "127.0.0.1".into(),
            port: 7000,
            local_port: 7001,
            url: "http://127.0.0.1:8080/serial".into(),
            public: false,
            running: None,
            status: String::new(),
            to_net: 0,
            from_net: 0,
        }
    }
}

fn notify(tx: &mpsc::Sender<Note>, note: Note) -> bool {
    let ok = tx.send(note).is_ok();
    crate::remote::wake();
    ok
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn spawn_reader(mut stream: TcpStream, tx: mpsc::Sender<Note>, stop: Arc<AtomicBool>, label: String) {
    let _ = std::thread::Builder::new().name("mimir-bridge-read".into()).spawn(move || {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
        let mut buffer = vec![0u8; 8192];
        while !stop.load(Ordering::SeqCst) {
            match stream.read(&mut buffer) {
                Ok(0) => {
                    notify(&tx, Note::Status(format!("{label} disconnected.")));
                    return;
                },
                Ok(count) => {
                    if !notify(&tx, Note::Data(buffer[..count].to_vec())) {
                        return;
                    }
                },
                Err(error) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {},
                Err(error) => {
                    notify(&tx, Note::Status(format!("{label}: {error}")));
                    return;
                },
            }
        }
    });
}

impl Bridge {
    pub fn start(&mut self) {
        let (to_net, to_net_rx) = mpsc::channel::<Vec<u8>>();
        let (from_tx, from_net) = mpsc::channel::<Note>();
        let stop = Arc::new(AtomicBool::new(false));
        let mode = self.mode;
        let host = self.host.trim().to_string();
        let port = self.port;
        let local_port = self.local_port;
        let url = self.url.trim().to_string();
        let bind = if self.public { "0.0.0.0" } else { "127.0.0.1" };
        let thread_stop = stop.clone();
        let spawned = std::thread::Builder::new().name("mimir-bridge".into()).spawn(move || {
            let stop = thread_stop;
            match mode {
                Mode::TcpClient => {
                    let stream = match TcpStream::connect((host.as_str(), port)) {
                        Ok(stream) => stream,
                        Err(error) => {
                            notify(&from_tx, Note::Status(format!("Could not connect to {host}:{port}: {error}")));
                            return;
                        },
                    };
                    notify(&from_tx, Note::Status(format!("Connected to {host}:{port}.")));
                    if let Ok(reader) = stream.try_clone() {
                        spawn_reader(reader, from_tx.clone(), stop.clone(), format!("{host}:{port}"));
                    }
                    let mut stream = stream;
                    while !stop.load(Ordering::SeqCst) {
                        match to_net_rx.recv_timeout(Duration::from_millis(200)) {
                            Ok(bytes) => {
                                if let Err(error) = stream.write_all(&bytes) {
                                    notify(&from_tx, Note::Status(format!("Sending failed: {error}")));
                                    return;
                                }
                            },
                            Err(mpsc::RecvTimeoutError::Timeout) => {},
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                    }
                },
                Mode::TcpServer => {
                    let listener = match TcpListener::bind((bind, port)) {
                        Ok(listener) => listener,
                        Err(error) => {
                            notify(&from_tx, Note::Status(format!("Could not listen on port {port}: {error}")));
                            return;
                        },
                    };
                    let _ = listener.set_nonblocking(true);
                    notify(&from_tx, Note::Status(format!("Listening on {bind}:{port}.")));
                    let clients: Arc<Mutex<Vec<TcpStream>>> = Arc::new(Mutex::new(Vec::new()));
                    while !stop.load(Ordering::SeqCst) {
                        if let Ok((stream, peer)) = listener.accept() {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_nodelay(true);
                            notify(&from_tx, Note::Status(format!("{peer} connected.")));
                            if let Ok(reader) = stream.try_clone() {
                                spawn_reader(reader, from_tx.clone(), stop.clone(), peer.to_string());
                            }
                            if let Ok(mut list) = clients.lock() {
                                list.push(stream);
                            }
                        }
                        match to_net_rx.recv_timeout(Duration::from_millis(50)) {
                            Ok(bytes) => {
                                if let Ok(mut list) = clients.lock() {
                                    list.retain_mut(|client| client.write_all(&bytes).is_ok());
                                }
                            },
                            Err(mpsc::RecvTimeoutError::Timeout) => {},
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                    }
                },
                Mode::Udp => {
                    let socket = match UdpSocket::bind((bind, local_port)) {
                        Ok(socket) => socket,
                        Err(error) => {
                            notify(&from_tx, Note::Status(format!("Could not use UDP port {local_port}: {error}")));
                            return;
                        },
                    };
                    let _ = socket.set_read_timeout(Some(Duration::from_millis(50)));
                    notify(&from_tx, Note::Status(format!("Sending to {host}:{port}, receiving on port {local_port}.")));
                    let mut buffer = vec![0u8; 65536];
                    while !stop.load(Ordering::SeqCst) {
                        if let Ok((count, _)) = socket.recv_from(&mut buffer) {
                            notify(&from_tx, Note::Data(buffer[..count].to_vec()));
                        }
                        loop {
                            match to_net_rx.try_recv() {
                                Ok(bytes) => {
                                    if let Err(error) = socket.send_to(&bytes, (host.as_str(), port)) {
                                        notify(&from_tx, Note::Status(format!("Sending failed: {error}")));
                                    }
                                },
                                Err(mpsc::TryRecvError::Empty) => break,
                                Err(mpsc::TryRecvError::Disconnected) => return,
                            }
                        }
                    }
                },
                Mode::HttpPost | Mode::HttpGet => {
                    notify(&from_tx, Note::Status(format!("Sending each received packet to {url}.")));
                    while !stop.load(Ordering::SeqCst) {
                        match to_net_rx.recv_timeout(Duration::from_millis(200)) {
                            Ok(bytes) => {
                                let result = if mode == Mode::HttpPost {
                                    ureq::post(&url).header("Content-Type", "application/octet-stream").send(&bytes[..]).map(|response| response.status().as_u16())
                                } else {
                                    let separator = if url.contains('?') { '&' } else { '?' };
                                    ureq::get(&format!("{url}{separator}data={}", hex(&bytes))).call().map(|response| response.status().as_u16())
                                };
                                if let Err(error) = result {
                                    notify(&from_tx, Note::Status(format!("Request failed: {error}")));
                                }
                            },
                            Err(mpsc::RecvTimeoutError::Timeout) => {},
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                    }
                },
            }
        });
        if spawned.is_ok() {
            self.running = Some(Running { to_net, from_net, stop });
            self.status = "Starting...".into();
        }
    }

    pub fn stop(&mut self) {
        self.running = None;
        self.status = "Stopped.".into();
    }

    pub fn forward(&mut self, bytes: &[u8]) {
        if let Some(running) = &self.running {
            if running.to_net.send(bytes.to_vec()).is_ok() {
                self.to_net += bytes.len() as u64;
            }
        }
    }

    pub fn take(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        if let Some(running) = &self.running {
            while let Ok(note) = running.from_net.try_recv() {
                match note {
                    Note::Data(bytes) => out.extend(bytes),
                    Note::Status(text) => self.status = text,
                }
            }
        }
        self.from_net += out.len() as u64;
        out
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Forward received packets to the network, and network data back to the connection.").small().weak());
        let running = self.running.is_some();
        ui.add_enabled_ui(!running, |ui| {
            egui::ComboBox::from_id_salt("mimir-bridge-mode").selected_text(self.mode.label()).width(160.0).show_ui(ui, |ui| {
                for mode in Mode::ALL {
                    ui.selectable_value(&mut self.mode, mode, mode.label());
                }
            });
            egui::Grid::new(egui::Id::unique("mimir-bridge-form")).num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| match self.mode {
                Mode::TcpClient => {
                    ui.label("Host");
                    ui.add(egui::TextEdit::singleline(&mut self.host).desired_width(150.0));
                    ui.end_row();
                    ui.label("Port");
                    ui.add(egui::DragValue::new(&mut self.port).range(1..=65535));
                    ui.end_row();
                },
                Mode::TcpServer => {
                    ui.label("Listen on port");
                    ui.add(egui::DragValue::new(&mut self.port).range(1..=65535));
                    ui.end_row();
                },
                Mode::Udp => {
                    ui.label("Send to");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.host).desired_width(110.0));
                        ui.add(egui::DragValue::new(&mut self.port).range(1..=65535));
                    });
                    ui.end_row();
                    ui.label("Receive on port");
                    ui.add(egui::DragValue::new(&mut self.local_port).range(1..=65535));
                    ui.end_row();
                },
                Mode::HttpPost | Mode::HttpGet => {
                    ui.label("URL");
                    ui.add(egui::TextEdit::singleline(&mut self.url).desired_width(200.0));
                    ui.end_row();
                },
            });
        });
        if matches!(self.mode, Mode::TcpServer | Mode::Udp) {
            ui.add_enabled(!running, egui::Checkbox::new(&mut self.public, "Reachable from other computers"));
        }
        if matches!(self.mode, Mode::HttpGet) {
            ui.label(RichText::new("Each packet is sent as ?data= followed by its bytes in hex.").small().weak());
        }
        ui.horizontal(|ui| {
            if running {
                if ui.button("Stop Forwarding").clicked() {
                    self.stop();
                }
            } else if ui.button("Start Forwarding").clicked() {
                self.start();
            }
            ui.label(RichText::new(format!("{} bytes out, {} in", self.to_net, self.from_net)).small().weak());
        });
        if !self.status.is_empty() {
            ui.label(RichText::new(&self.status).small());
        }
    }
}

// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use egui::RichText;

pub fn link_dir() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir).join("mimir-ports"),
        None => std::env::temp_dir().join(format!("mimir-ports-{}", std::env::var("USER").unwrap_or_default())),
    }
}

#[cfg(unix)]
mod pty {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

    pub struct End {
        pub master: OwnedFd,
        pub slave: OwnedFd,
        pub device: String,
    }

    pub fn open() -> Result<End, String> {
        let mut master: libc::c_int = -1;
        let mut slave: libc::c_int = -1;
        let result = unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null(), std::ptr::null()) };
        if result != 0 {
            return Err(format!("openpty failed: {}", std::io::Error::last_os_error()));
        }
        let master = unsafe { OwnedFd::from_raw_fd(master) };
        let slave = unsafe { OwnedFd::from_raw_fd(slave) };
        unsafe {
            let mut termios: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(slave.as_raw_fd(), &mut termios) == 0 {
                libc::cfmakeraw(&mut termios);
                libc::tcsetattr(slave.as_raw_fd(), libc::TCSANOW, &termios);
            }
            let flags = libc::fcntl(master.as_raw_fd(), libc::F_GETFL);
            libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
        let device = std::fs::read_link(format!("/proc/self/fd/{}", slave.as_raw_fd())).map(|path| path.display().to_string()).unwrap_or_else(|_| {
            let mut buffer = [0 as libc::c_char; 128];
            unsafe {
                if libc::ptsname_r(master.as_raw_fd(), buffer.as_mut_ptr(), buffer.len()) == 0 {
                    std::ffi::CStr::from_ptr(buffer.as_ptr()).to_string_lossy().into_owned()
                } else {
                    String::new()
                }
            }
        });
        Ok(End { master, slave, device })
    }

    pub fn read(fd: RawFd, buffer: &mut [u8]) -> isize {
        unsafe { libc::read(fd, buffer.as_mut_ptr() as *mut libc::c_void, buffer.len()) }
    }

    pub fn write(fd: RawFd, bytes: &[u8]) -> isize {
        unsafe { libc::write(fd, bytes.as_ptr() as *const libc::c_void, bytes.len()) }
    }

    pub fn wait(fds: &[RawFd], millis: i32) -> Vec<bool> {
        let mut polls: Vec<libc::pollfd> = fds.iter().map(|&fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }).collect();
        let ready = unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as libc::nfds_t, millis) };
        if ready <= 0 {
            return vec![false; fds.len()];
        }
        polls.iter().map(|poll| poll.revents & libc::POLLIN != 0).collect()
    }
}

fn make_link(device: &str) -> Option<PathBuf> {
    let dir = link_dir();
    std::fs::create_dir_all(&dir).ok()?;
    for index in 0..256 {
        let link = dir.join(format!("ttyMimir{index}"));
        if std::fs::symlink_metadata(&link).is_ok() {
            if std::fs::metadata(&link).is_ok() {
                continue;
            }
            let _ = std::fs::remove_file(&link);
        }
        #[cfg(unix)]
        if std::os::unix::fs::symlink(device, &link).is_ok() {
            return Some(link);
        }
    }
    None
}

pub struct Pair {
    pub devices: [String; 2],
    pub links: [Option<PathBuf>; 2],
    pub transferred: Arc<[std::sync::atomic::AtomicU64; 2]>,
    stop: Arc<AtomicBool>,
}

impl Drop for Pair {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for link in self.links.iter().flatten() {
            let _ = std::fs::remove_file(link);
        }
    }
}

static PAIRS: Mutex<Vec<Pair>> = Mutex::new(Vec::new());

#[cfg(unix)]
pub fn create_pair() -> Result<(), String> {
    use std::os::fd::AsRawFd;
    let a = pty::open()?;
    let b = pty::open()?;
    let stop = Arc::new(AtomicBool::new(false));
    let transferred = Arc::new([std::sync::atomic::AtomicU64::new(0), std::sync::atomic::AtomicU64::new(0)]);
    let devices = [a.device.clone(), b.device.clone()];
    let links = [make_link(&a.device), make_link(&b.device)];
    let thread_stop = stop.clone();
    let counts = transferred.clone();
    std::thread::Builder::new()
        .name("mimir-null-modem".into())
        .spawn(move || {
            let ends = [a, b];
            let fds = [ends[0].master.as_raw_fd(), ends[1].master.as_raw_fd()];
            let mut buffer = vec![0u8; 8192];
            while !thread_stop.load(Ordering::SeqCst) {
                let ready = pty::wait(&fds, 200);
                for side in 0..2 {
                    if !ready[side] {
                        continue;
                    }
                    let count = pty::read(fds[side], &mut buffer);
                    if count > 0 {
                        let _ = pty::write(fds[1 - side], &buffer[..count as usize]);
                        counts[side].fetch_add(count as u64, Ordering::Relaxed);
                    }
                }
            }
            drop(ends);
        })
        .map_err(|error| error.to_string())?;
    if let Ok(mut pairs) = PAIRS.lock() {
        pairs.push(Pair { devices, links, transferred, stop });
    }
    Ok(())
}

pub fn describe() -> String {
    PAIRS
        .lock()
        .map(|pairs| {
            pairs
                .iter()
                .map(|pair| {
                    let name = |side: usize| pair.links[side].as_ref().map(|link| link.display().to_string()).unwrap_or_else(|| pair.devices[side].clone());
                    format!("{} <-> {}", name(0), name(1))
                })
                .collect::<Vec<_>>()
                .join("; ")
        })
        .unwrap_or_default()
}

#[cfg(not(unix))]
pub fn create_pair() -> Result<(), String> {
    Err("Virtual ports need a Unix pseudo-terminal and are not available on this system.".into())
}

pub struct Splitter {
    pub devices: Vec<String>,
    pub links: Vec<Option<PathBuf>>,
    #[cfg(unix)]
    masters: Vec<std::os::fd::OwnedFd>,
    incoming: mpsc::Receiver<Vec<u8>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Splitter {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for link in self.links.iter().flatten() {
            let _ = std::fs::remove_file(link);
        }
    }
}

impl Splitter {
    #[cfg(unix)]
    pub fn new(count: usize) -> Result<Splitter, String> {
        use std::os::fd::AsRawFd;
        let mut ends = Vec::new();
        for _ in 0..count.clamp(1, 8) {
            ends.push(pty::open()?);
        }
        let devices: Vec<String> = ends.iter().map(|end| end.device.clone()).collect();
        let links = devices.iter().map(|device| make_link(device)).collect();
        let mut masters = Vec::new();
        let mut readers = Vec::new();
        let mut slaves = Vec::new();
        for end in ends {
            let copy = end.master.try_clone().map_err(|error| error.to_string())?;
            readers.push(copy);
            masters.push(end.master);
            slaves.push(end.slave);
        }
        let (sender, incoming) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        std::thread::Builder::new()
            .name("mimir-port-share".into())
            .spawn(move || {
                let _slaves = slaves;
                let fds: Vec<i32> = readers.iter().map(|fd| fd.as_raw_fd()).collect();
                let mut buffer = vec![0u8; 8192];
                while !thread_stop.load(Ordering::SeqCst) {
                    let ready = pty::wait(&fds, 200);
                    for (index, fd) in fds.iter().enumerate() {
                        if ready[index] {
                            let count = pty::read(*fd, &mut buffer);
                            if count > 0 {
                                if sender.send(buffer[..count as usize].to_vec()).is_err() {
                                    return;
                                }
                                crate::remote::wake();
                            }
                        }
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Splitter { devices, links, masters, incoming, stop })
    }

    #[cfg(not(unix))]
    pub fn new(_count: usize) -> Result<Splitter, String> {
        Err("Sharing a port needs Unix pseudo-terminals and is not available on this system.".into())
    }

    pub fn feed(&self, bytes: &[u8]) {
        #[cfg(unix)]
        for master in &self.masters {
            use std::os::fd::AsRawFd;
            let _ = pty::write(master.as_raw_fd(), bytes);
        }
        #[cfg(not(unix))]
        let _ = bytes;
    }

    pub fn take(&self) -> Vec<u8> {
        let mut out = Vec::new();
        while let Ok(bytes) = self.incoming.try_recv() {
            out.extend(bytes);
        }
        out
    }
}

#[derive(Default)]
pub struct Ports {
    pub message: Option<String>,
}

impl Ports {
    pub fn show(&mut self, ui: &mut egui::Ui) {
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(24, 16)).show(ui, |ui| {
            ui.heading("Virtual Serial Ports");
            ui.label(RichText::new("A virtual null-modem cable: two linked ports where whatever one program writes to one end, the program on the other end reads. Useful to test serial software without hardware.").weak());
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!(
                    "Each end is a pseudo-terminal under /dev/pts with a stable link in {}. Baud rate, parity and the RTS, DTR, CTS and DSR lines are not carried over; the data is passed through as fast as the programs read it. The ports exist while Mimir runs.",
                    link_dir().display()
                ))
                .small()
                .weak(),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Create Port Pair").clicked() {
                    self.message = create_pair().err();
                }
                if let Some(message) = &self.message {
                    ui.label(RichText::new(message).color(ui.visuals().error_fg_color));
                }
            });
            ui.add_space(8.0);
            let mut remove = None;
            if let Ok(pairs) = PAIRS.lock() {
                if pairs.is_empty() {
                    ui.label(RichText::new("No virtual ports yet.").weak());
                }
                for (index, pair) in pairs.iter().enumerate() {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("Pair {}", index + 1)).strong());
                            if ui.small_button("Remove").clicked() {
                                remove = Some(index);
                            }
                        });
                        for side in 0..2 {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&pair.devices[side]).monospace());
                                if let Some(link) = &pair.links[side] {
                                    ui.label(RichText::new(link.display().to_string()).monospace().weak());
                                }
                                if ui.small_button("Copy").clicked() {
                                    let text = pair.links[side].as_ref().map(|link| link.display().to_string()).unwrap_or_else(|| pair.devices[side].clone());
                                    ui.ctx().copy_text(text);
                                }
                                ui.label(RichText::new(format!("{} bytes sent", pair.transferred[side].load(Ordering::Relaxed))).small().weak());
                            });
                        }
                    });
                }
            }
            if let Some(index) = remove {
                if let Ok(mut pairs) = PAIRS.lock() {
                    if index < pairs.len() {
                        pairs.remove(index);
                    }
                }
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
        });
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn null_modem_passes_data() {
        create_pair().unwrap();
        let (first, second) = {
            let pairs = PAIRS.lock().unwrap();
            let pair = pairs.last().unwrap();
            (pair.devices[0].clone(), pair.devices[1].clone())
        };
        let mut a = std::fs::OpenOptions::new().read(true).write(true).open(&first).unwrap();
        let mut b = std::fs::OpenOptions::new().read(true).write(true).open(&second).unwrap();
        a.write_all(b"ping").unwrap();
        let mut buffer = [0u8; 4];
        b.read_exact(&mut buffer).unwrap();
        assert_eq!(&buffer, b"ping");
        PAIRS.lock().unwrap().clear();
    }
}

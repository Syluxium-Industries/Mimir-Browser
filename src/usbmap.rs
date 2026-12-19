// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::{Path, PathBuf};
use std::time::Instant;

use egui::RichText;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Port {
    pub name: String,
    pub device: String,
    pub driver: String,
    pub links: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub sys: PathBuf,
    pub id: String,
    pub vendor: String,
    pub product: String,
    pub manufacturer: String,
    pub name: String,
    pub serial: String,
    pub bus: String,
    pub number: String,
    pub speed: String,
    pub ports: Vec<Port>,
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).map(|text| text.trim().to_string()).unwrap_or_default()
}

pub fn scan(root: &Path, tty_root: &Path, serial_root: &Path) -> (Vec<Device>, Vec<Port>) {
    let mut devices = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.contains(':') {
                continue;
            }
            let path = entry.path();
            let sys = std::fs::canonicalize(&path).unwrap_or(path.clone());
            let vendor = read(&path.join("idVendor"));
            if vendor.is_empty() {
                continue;
            }
            devices.push(Device {
                sys,
                id: name,
                product: read(&path.join("idProduct")),
                vendor,
                manufacturer: read(&path.join("manufacturer")),
                name: read(&path.join("product")),
                serial: read(&path.join("serial")),
                bus: read(&path.join("busnum")),
                number: read(&path.join("devnum")),
                speed: read(&path.join("speed")),
                ports: Vec::new(),
            });
        }
    }
    devices.sort_by(|a, b| (a.bus.parse::<u32>().unwrap_or(0), a.number.parse::<u32>().unwrap_or(0)).cmp(&(b.bus.parse::<u32>().unwrap_or(0), b.number.parse::<u32>().unwrap_or(0))));
    let mut links: Vec<(String, PathBuf)> = Vec::new();
    for folder in ["by-id", "by-path"] {
        if let Ok(entries) = std::fs::read_dir(serial_root.join(folder)) {
            for entry in entries.flatten() {
                if let Ok(target) = std::fs::canonicalize(entry.path()) {
                    links.push((entry.path().display().to_string(), target));
                }
            }
        }
    }
    let mut others = Vec::new();
    if let Ok(entries) = std::fs::read_dir(tty_root) {
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            let device_link = entry.path().join("device");
            let Ok(device_path) = std::fs::canonicalize(&device_link) else {
                continue;
            };
            let driver = std::fs::read_link(device_path.join("driver")).ok().and_then(|link| link.file_name().map(|name| name.to_string_lossy().into_owned())).unwrap_or_default();
            if name.starts_with("ttyS") && read(&entry.path().join("type")) == "0" {
                continue;
            }
            let dev = format!("/dev/{name}");
            let port_links = links.iter().filter(|(_, target)| target.file_name().map(|file| file.to_string_lossy() == name.as_str()).unwrap_or(false)).map(|(link, _)| link.clone()).collect();
            let port = Port { name: name.clone(), device: dev, driver, links: port_links };
            match devices.iter_mut().filter(|device| device_path.starts_with(&device.sys)).max_by_key(|device| device.sys.as_os_str().len()) {
                Some(device) => device.ports.push(port),
                None => others.push(port),
            }
        }
    }
    (devices, others)
}

pub struct UsbMap {
    devices: Vec<Device>,
    others: Vec<Port>,
    scanned: Option<Instant>,
    pub only_serial: bool,
    pub opens: Vec<String>,
}

impl Default for UsbMap {
    fn default() -> Self {
        Self { devices: Vec::new(), others: Vec::new(), scanned: None, only_serial: false, opens: Vec::new() }
    }
}

impl UsbMap {
    pub fn refresh(&mut self) {
        let (devices, others) = scan(Path::new("/sys/bus/usb/devices"), Path::new("/sys/class/tty"), Path::new("/dev/serial"));
        self.devices = devices;
        self.others = others;
        self.scanned = Some(Instant::now());
    }

    pub fn summary(&self) -> String {
        let ports: usize = self.devices.iter().map(|device| device.ports.len()).sum();
        format!("{} USB devices, {} USB serial ports, {} other serial ports", self.devices.len(), ports, self.others.len())
    }

    fn port_row(ui: &mut egui::Ui, port: &Port, opens: &mut Vec<String>) {
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            ui.label(RichText::new(&port.device).monospace().strong());
            if !port.driver.is_empty() {
                ui.label(RichText::new(format!("driver {}", port.driver)).small().weak());
            }
            if ui.small_button("Open").on_hover_text("Open this port in a new terminal tab").clicked() {
                opens.push(port.device.clone());
            }
        });
        for link in &port.links {
            ui.horizontal(|ui| {
                ui.add_space(36.0);
                ui.label(RichText::new(link).monospace().small().weak());
            });
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        if self.scanned.is_none_or(|when| when.elapsed().as_secs() >= 2) {
            self.refresh();
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(2));
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(24, 16)).show(ui, |ui| {
            ui.heading("USB Map");
            ui.label(RichText::new("USB devices on this computer and the serial ports that belong to them. The list updates when you plug devices in or out.").weak());
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(self.summary()).small());
                ui.checkbox(&mut self.only_serial, "Only devices with serial ports");
                if ui.button("Refresh").clicked() {
                    self.refresh();
                }
            });
            ui.separator();
            let mut opens = Vec::new();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                if self.devices.is_empty() && !cfg!(target_os = "linux") {
                    ui.label("The USB map reads Linux system information and is not available here.");
                }
                for device in &self.devices {
                    if self.only_serial && device.ports.is_empty() {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("Bus {:0>3} Device {:0>3}", device.bus, device.number)).monospace().weak());
                        ui.label(RichText::new(format!("{}:{}", device.vendor, device.product)).monospace());
                        let title = [device.manufacturer.as_str(), device.name.as_str()].iter().filter(|part| !part.is_empty()).copied().collect::<Vec<_>>().join(" ");
                        ui.label(RichText::new(if title.is_empty() { "Unnamed device".to_string() } else { title }).strong());
                    });
                    ui.horizontal(|ui| {
                        ui.add_space(18.0);
                        let mut details = vec![format!("port {}", device.id)];
                        if !device.speed.is_empty() {
                            details.push(format!("{} Mbit/s", device.speed));
                        }
                        if !device.serial.is_empty() {
                            details.push(format!("serial number {}", device.serial));
                        }
                        ui.label(RichText::new(details.join(", ")).small().weak());
                    });
                    for port in &device.ports {
                        Self::port_row(ui, port, &mut opens);
                    }
                    ui.add_space(4.0);
                }
                if !self.others.is_empty() {
                    ui.separator();
                    ui.label(RichText::new("Serial ports not on USB").strong());
                    for port in &self.others {
                        Self::port_row(ui, port, &mut opens);
                    }
                }
            });
            self.opens.extend(opens);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_ports_to_devices() {
        let root = std::env::temp_dir().join(format!("mimir-usbmap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let device = root.join("sys/devices/pci0/usb1/1-2");
        let interface = device.join("1-2:1.0");
        let tty_dev = interface.join("ttyUSB0");
        std::fs::create_dir_all(&tty_dev).unwrap();
        std::fs::write(device.join("idVendor"), "1a86\n").unwrap();
        std::fs::write(device.join("idProduct"), "7523\n").unwrap();
        std::fs::write(device.join("product"), "USB Serial\n").unwrap();
        std::fs::write(device.join("busnum"), "1\n").unwrap();
        std::fs::write(device.join("devnum"), "4\n").unwrap();
        let bus = root.join("bus");
        std::fs::create_dir_all(&bus).unwrap();
        std::os::unix::fs::symlink(&device, bus.join("1-2")).unwrap();
        std::os::unix::fs::symlink(&interface, bus.join("1-2:1.0")).unwrap();
        let tty = root.join("tty/ttyUSB0");
        std::fs::create_dir_all(&tty).unwrap();
        std::os::unix::fs::symlink(&tty_dev, tty.join("device")).unwrap();
        let by_id = root.join("serial/by-id");
        std::fs::create_dir_all(&by_id).unwrap();
        let dev = root.join("dev");
        std::fs::create_dir_all(&dev).unwrap();
        std::fs::write(dev.join("ttyUSB0"), "").unwrap();
        std::os::unix::fs::symlink(dev.join("ttyUSB0"), by_id.join("usb-1a86_USB_Serial-if00-port0")).unwrap();
        let (devices, others) = scan(&bus, &root.join("tty"), &root.join("serial"));
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].ports.len(), 1);
        assert_eq!(devices[0].ports[0].device, "/dev/ttyUSB0");
        assert_eq!(devices[0].ports[0].links.len(), 1);
        assert!(others.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}

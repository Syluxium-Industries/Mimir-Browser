// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use wayland_backend::client::{Backend, ObjectId};
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_data_source::{self, WlDataSource};
use wayland_client::protocol::wl_pointer::{self, WlPointer};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::{self, WlSeat};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, event_created_child};

const URI_LIST: &str = "text/uri-list";
const MOZ_URL: &str = "text/x-moz-url";
const TEXT_TYPES: [&str; 4] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING"];
const MIMIR_TAB: &str = "application/x-mimir-tab";
const MIMIR_TAB_FROM: &str = "application/x-mimir-tab-from-";

pub enum DropEvent {
    Hover,
    Cancel,
    Dropped(Vec<PathBuf>),
    Links(Vec<String>),
    TabDropped(String, f64),
    DragFinished,
    DragCancelled,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Incoming {
    Files(&'static str),
    Tab,
    OwnTab,
}

#[derive(Default)]
struct Shared {
    manager: Option<WlDataDeviceManager>,
    devices: Vec<WlDataDevice>,
    press: Option<u32>,
    payload: Option<String>,
    source: Option<WlDataSource>,
    dropped_on_self: bool,
    token: Option<String>,
}

pub struct State {
    surface: usize,
    seats: Vec<WlSeat>,
    pointers: Vec<WlPointer>,
    on_surface: bool,
    offers: Vec<(WlDataOffer, Vec<String>)>,
    current: Option<(WlDataOffer, Incoming)>,
    x: f64,
    shared: Arc<Mutex<Shared>>,
    sender: Sender<DropEvent>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

pub struct Dragger {
    shared: Arc<Mutex<Shared>>,
    connection: Connection,
    handle: QueueHandle<State>,
    origin: WlSurface,
}

fn own_marker() -> String {
    format!("{MIMIR_TAB_FROM}{}", std::process::id())
}

impl Dragger {
    pub fn start_drag(&self, payload: String) -> bool {
        let mut shared = self.shared.lock().unwrap();
        let (Some(manager), Some(device), Some(serial)) = (shared.manager.clone(), shared.devices.first().cloned(), shared.press) else {
            return false;
        };
        if shared.source.is_some() {
            return false;
        }
        let source = manager.create_data_source(&self.handle, ());
        source.offer(MIMIR_TAB.into());
        source.offer(own_marker());
        if source.version() >= 3 {
            source.set_actions(DndAction::Move | DndAction::Copy);
        }
        device.start_drag(Some(&source), &self.origin, None, serial);
        let token = format!("{:016x}{:016x}", rand::random::<u64>(), rand::random::<u64>());
        shared.payload = Some(format!("{token}\n{payload}"));
        shared.token = Some(token);
        shared.source = Some(source);
        shared.dropped_on_self = false;
        drop(shared);
        self.connection.flush().is_ok()
    }
}

impl State {
    fn send(&self, event: DropEvent) {
        let _ = self.sender.send(event);
        (self.wake)();
    }

    fn types(&self, offer: &WlDataOffer) -> Vec<String> {
        self.offers.iter().find(|(known, _)| known == offer).map(|(_, types)| types.clone()).unwrap_or_default()
    }

    fn forget(&mut self, offer: &WlDataOffer) {
        self.offers.retain(|(known, _)| known != offer);
        if self.current.as_ref().is_some_and(|(current, _)| current == offer) {
            self.current = None;
        }
        offer.destroy();
    }

    fn end_source(&mut self) -> bool {
        let mut shared = self.shared.lock().unwrap();
        if let Some(source) = shared.source.take() {
            source.destroy();
        }
        shared.payload = None;
        std::mem::take(&mut shared.dropped_on_self)
    }
}

pub fn start(display: *mut std::ffi::c_void, surface: *mut std::ffi::c_void, wake: Arc<dyn Fn() + Send + Sync>) -> Option<(Receiver<DropEvent>, Dragger)> {
    let backend = unsafe { Backend::from_foreign_display(display.cast()) };
    let connection = Connection::from_backend(backend);
    let mut queue = connection.new_event_queue();
    let handle = queue.handle();
    let (sender, receiver) = channel();
    let shared = Arc::new(Mutex::new(Shared::default()));
    let origin_id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.cast()) }.ok()?;
    let origin = WlSurface::from_id(&connection, origin_id).ok()?;
    let mut state = State {
        surface: surface as usize,
        seats: Vec::new(),
        pointers: Vec::new(),
        on_surface: false,
        offers: Vec::new(),
        current: None,
        x: 0.0,
        shared: shared.clone(),
        sender,
        wake,
    };
    connection.display().get_registry(&handle, ());
    queue.roundtrip(&mut state).ok()?;
    let manager = shared.lock().unwrap().manager.clone()?;
    for seat in state.seats.clone() {
        let device = manager.get_data_device(&seat, &handle, ());
        shared.lock().unwrap().devices.push(device);
    }
    let dragger = Dragger { shared, connection: connection.clone(), handle: handle.clone(), origin };
    std::thread::Builder::new()
        .name("mimir-drop".into())
        .spawn(move || {
            while queue.blocking_dispatch(&mut state).is_ok() {}
        })
        .ok()?;
    Some((receiver, dragger))
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(state: &mut Self, registry: &WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, handle: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, version } = event {
            match interface.as_str() {
                "wl_data_device_manager" => {
                    let mut shared = state.shared.lock().unwrap();
                    if shared.manager.is_none() {
                        shared.manager = Some(registry.bind::<WlDataDeviceManager, _, _>(name, version.min(3), handle, ()));
                    }
                },
                "wl_seat" => {
                    let seat = registry.bind::<WlSeat, _, _>(name, version.min(5), handle, ());
                    let mut shared = state.shared.lock().unwrap();
                    if let Some(manager) = shared.manager.clone() {
                        shared.devices.push(manager.get_data_device(&seat, handle, ()));
                    }
                    drop(shared);
                    state.seats.push(seat);
                },
                _ => {},
            }
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(state: &mut Self, seat: &WlSeat, event: wl_seat::Event, _: &(), _: &Connection, handle: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(capabilities) } = event {
            if capabilities.contains(wl_seat::Capability::Pointer) && state.pointers.is_empty() {
                state.pointers.push(seat.get_pointer(handle, ()));
            }
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(state: &mut Self, _: &WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_pointer::Event::Enter { surface, .. } => state.on_surface = surface.id().as_ptr() as usize == state.surface,
            wl_pointer::Event::Leave { .. } => state.on_surface = false,
            wl_pointer::Event::Button { serial, state: WEnum::Value(wl_pointer::ButtonState::Pressed), .. } if state.on_surface => {
                state.shared.lock().unwrap().press = Some(serial);
            },
            _ => {},
        }
    }
}

impl Dispatch<WlDataDeviceManager, ()> for State {
    fn event(_: &mut Self, _: &WlDataDeviceManager, _: wayland_client::protocol::wl_data_device_manager::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlDataSource, ()> for State {
    fn event(state: &mut Self, _: &WlDataSource, event: wl_data_source::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_data_source::Event::Send { mime_type, fd } => {
                if mime_type == MIMIR_TAB {
                    let payload = state.shared.lock().unwrap().payload.clone().unwrap_or_default();
                    let mut file = std::fs::File::from(fd);
                    let _ = file.write_all(payload.as_bytes());
                }
            },
            wl_data_source::Event::DndFinished => {
                let taken = state.shared.lock().unwrap().token.take().is_some_and(|token| std::fs::remove_file(taken_path(&token)).is_ok());
                if !state.end_source() {
                    state.send(if taken { DropEvent::DragFinished } else { DropEvent::DragCancelled });
                }
            },
            wl_data_source::Event::Cancelled => {
                if let Some(token) = state.shared.lock().unwrap().token.take() {
                    let _ = std::fs::remove_file(taken_path(&token));
                }
                if !state.end_source() {
                    state.send(DropEvent::DragCancelled);
                }
            },
            _ => {},
        }
    }
}

impl Dispatch<WlDataOffer, ()> for State {
    fn event(state: &mut Self, offer: &WlDataOffer, event: wl_data_offer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            match state.offers.iter_mut().find(|(known, _)| known == offer) {
                Some((_, types)) => types.push(mime_type),
                None => state.offers.push((offer.clone(), vec![mime_type])),
            }
        }
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(state: &mut Self, _: &WlDataDevice, event: wl_data_device::Event, _: &(), connection: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_data_device::Event::DataOffer { id } => state.offers.push((id, Vec::new())),
            wl_data_device::Event::Enter { serial, surface, id, x, .. } => {
                let Some(offer) = id else {
                    return;
                };
                let ours = surface.id().as_ptr() as usize == state.surface;
                let types = state.types(&offer);
                let kind = if !ours {
                    None
                } else if types.iter().any(|kind| kind == MIMIR_TAB) {
                    Some(if types.iter().any(|kind| *kind == own_marker()) { Incoming::OwnTab } else { Incoming::Tab })
                } else if let Some(mime) = [URI_LIST, MOZ_URL].into_iter().chain(TEXT_TYPES).find(|mime| types.iter().any(|kind| kind == mime)) {
                    Some(Incoming::Files(mime))
                } else {
                    None
                };
                match kind {
                    Some(kind) => {
                        let mime = if let Incoming::Files(mime) = kind { mime } else { MIMIR_TAB };
                        offer.accept(serial, Some(mime.into()));
                        if offer.version() >= 3 {
                            let preferred = if matches!(kind, Incoming::Files(_)) { DndAction::Copy } else { DndAction::Move };
                            offer.set_actions(DndAction::Copy | DndAction::Move, preferred);
                        }
                        state.x = x;
                        state.current = Some((offer, kind));
                        if kind != Incoming::OwnTab {
                            state.send(DropEvent::Hover);
                        }
                    },
                    None => offer.accept(serial, None),
                }
            },
            wl_data_device::Event::Motion { x, .. } => state.x = x,
            wl_data_device::Event::Leave => {
                if let Some((offer, kind)) = state.current.take() {
                    state.forget(&offer);
                    if kind != Incoming::OwnTab {
                        state.send(DropEvent::Cancel);
                    }
                }
            },
            wl_data_device::Event::Drop => {
                let Some((offer, kind)) = state.current.take() else {
                    return;
                };
                match kind {
                    Incoming::OwnTab => {
                        state.shared.lock().unwrap().dropped_on_self = true;
                        if offer.version() >= 3 {
                            offer.finish();
                        }
                        state.forget(&offer);
                    },
                    Incoming::Tab => {
                        let raw = receive(&offer, MIMIR_TAB, connection);
                        let payload = match raw.split_once('\n') {
                            Some((token, rest)) if token.len() == 32 && token.chars().all(|character| character.is_ascii_hexdigit()) => {
                                let _ = std::fs::write(taken_path(token), b"");
                                rest.to_string()
                            },
                            _ => String::new(),
                        };
                        if offer.version() >= 3 {
                            offer.finish();
                        }
                        state.forget(&offer);
                        if payload.is_empty() {
                            state.send(DropEvent::Cancel);
                        } else {
                            let x = state.x;
                            state.send(DropEvent::TabDropped(payload, x));
                        }
                    },
                    Incoming::Files(mime) => {
                        let raw = receive_bytes(&offer, mime, connection);
                        if offer.version() >= 3 {
                            offer.finish();
                        }
                        state.forget(&offer);
                        let text = if mime == MOZ_URL { decode_moz_url(&raw) } else { String::from_utf8_lossy(&raw).into_owned() };
                        let mut paths = Vec::new();
                        let mut links = Vec::new();
                        let lines: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')).collect();
                        for (index, line) in lines.iter().enumerate() {
                            if mime == MOZ_URL && index % 2 == 1 {
                                continue;
                            }
                            let Ok(url) = url::Url::parse(line) else {
                                continue;
                            };
                            match url.scheme() {
                                "file" => paths.extend(url.to_file_path().ok()),
                                "http" | "https" | "ftp" | "sftp" | "ssh" => links.push(url.to_string()),
                                _ => {},
                            }
                        }
                        if !links.is_empty() {
                            state.send(DropEvent::Links(links));
                        }
                        if !paths.is_empty() {
                            state.send(DropEvent::Dropped(paths));
                        } else if state_links_empty(&lines) {
                            state.send(DropEvent::Cancel);
                        }
                    },
                }
            },
            wl_data_device::Event::Selection { id: Some(offer) } => {
                if state.current.as_ref().is_none_or(|(current, _)| *current != offer) {
                    state.forget(&offer);
                }
            },
            _ => {},
        }
    }

    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

fn state_links_empty(lines: &[&str]) -> bool {
    !lines.iter().any(|line| url::Url::parse(line).is_ok_and(|url| matches!(url.scheme(), "http" | "https" | "ftp" | "sftp" | "ssh")))
}

fn decode_moz_url(raw: &[u8]) -> String {
    if raw.len() >= 2 && raw.len() % 2 == 0 && raw.iter().skip(1).step_by(2).filter(|byte| **byte == 0).count() * 2 >= raw.len() / 2 {
        let units: Vec<u16> = raw.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
        return String::from_utf16_lossy(&units).trim_end_matches('\0').to_string();
    }
    String::from_utf8_lossy(raw).into_owned()
}

fn taken_path(token: &str) -> std::path::PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    dir.join(format!("mimir-tab-taken-{token}"))
}

fn receive_bytes(offer: &WlDataOffer, mime: &str, connection: &Connection) -> Vec<u8> {
    let Ok((mut reader, writer)) = std::io::pipe() else {
        return Vec::new();
    };
    offer.receive(mime.into(), std::os::fd::AsFd::as_fd(&writer));
    drop(writer);
    let _ = connection.flush();
    let mut bytes = Vec::new();
    let _ = reader.read_to_end(&mut bytes);
    bytes
}

fn receive(offer: &WlDataOffer, mime: &str, connection: &Connection) -> String {
    let Ok((mut reader, writer)) = std::io::pipe() else {
        return String::new();
    };
    offer.receive(mime.into(), std::os::fd::AsFd::as_fd(&writer));
    drop(writer);
    let _ = connection.flush();
    let mut text = String::new();
    let _ = reader.read_to_string(&mut text);
    text
}

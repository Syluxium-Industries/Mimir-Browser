// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use wayland_backend::client::Backend;
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};

const URI_LIST: &str = "text/uri-list";

pub enum DropEvent {
    Hover,
    Cancel,
    Dropped(Vec<PathBuf>),
}

struct State {
    surface: usize,
    manager: Option<WlDataDeviceManager>,
    seats: Vec<WlSeat>,
    devices: Vec<WlDataDevice>,
    offers: Vec<(WlDataOffer, Vec<String>)>,
    current: Option<WlDataOffer>,
    sender: Sender<DropEvent>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl State {
    fn send(&self, event: DropEvent) {
        let _ = self.sender.send(event);
        (self.wake)();
    }

    fn has_files(&self, offer: &WlDataOffer) -> bool {
        self.offers.iter().any(|(known, types)| known == offer && types.iter().any(|kind| kind == URI_LIST))
    }

    fn forget(&mut self, offer: &WlDataOffer) {
        self.offers.retain(|(known, _)| known != offer);
        if self.current.as_ref() == Some(offer) {
            self.current = None;
        }
        offer.destroy();
    }
}

pub fn start(display: *mut std::ffi::c_void, surface: *mut std::ffi::c_void, wake: Arc<dyn Fn() + Send + Sync>) -> Option<Receiver<DropEvent>> {
    let backend = unsafe { Backend::from_foreign_display(display.cast()) };
    let connection = Connection::from_backend(backend);
    let mut queue = connection.new_event_queue();
    let handle = queue.handle();
    let (sender, receiver) = channel();
    let mut state = State { surface: surface as usize, manager: None, seats: Vec::new(), devices: Vec::new(), offers: Vec::new(), current: None, sender, wake };
    connection.display().get_registry(&handle, ());
    queue.roundtrip(&mut state).ok()?;
    let manager = state.manager.clone()?;
    for seat in state.seats.clone() {
        state.devices.push(manager.get_data_device(&seat, &handle, ()));
    }
    std::thread::Builder::new()
        .name("mimir-drop".into())
        .spawn(move || {
            while queue.blocking_dispatch(&mut state).is_ok() {}
        })
        .ok()?;
    Some(receiver)
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(state: &mut Self, registry: &WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, handle: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, version } = event {
            match interface.as_str() {
                "wl_data_device_manager" if state.manager.is_none() => {
                    state.manager = Some(registry.bind::<WlDataDeviceManager, _, _>(name, version.min(3), handle, ()));
                },
                "wl_seat" => {
                    let seat = registry.bind::<WlSeat, _, _>(name, version.min(5), handle, ());
                    if let Some(manager) = &state.manager {
                        state.devices.push(manager.get_data_device(&seat, handle, ()));
                    }
                    state.seats.push(seat);
                },
                _ => {},
            }
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(_: &mut Self, _: &WlSeat, _: wayland_client::protocol::wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlDataDeviceManager, ()> for State {
    fn event(_: &mut Self, _: &WlDataDeviceManager, _: wayland_client::protocol::wl_data_device_manager::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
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
            wl_data_device::Event::Enter { serial, surface, id, .. } => {
                let Some(offer) = id else {
                    return;
                };
                let ours = surface.id().as_ptr() as usize == state.surface;
                if ours && state.has_files(&offer) {
                    offer.accept(serial, Some(URI_LIST.into()));
                    if offer.version() >= 3 {
                        offer.set_actions(DndAction::Copy | DndAction::Move, DndAction::Copy);
                    }
                    state.current = Some(offer);
                    state.send(DropEvent::Hover);
                } else {
                    offer.accept(serial, None);
                }
            },
            wl_data_device::Event::Leave => {
                if let Some(offer) = state.current.take() {
                    state.forget(&offer);
                    state.send(DropEvent::Cancel);
                }
            },
            wl_data_device::Event::Drop => {
                let Some(offer) = state.current.take() else {
                    return;
                };
                let paths = receive(&offer, connection);
                if offer.version() >= 3 {
                    offer.finish();
                }
                state.forget(&offer);
                state.send(if paths.is_empty() { DropEvent::Cancel } else { DropEvent::Dropped(paths) });
            },
            wl_data_device::Event::Selection { id: Some(offer) } => {
                if state.current.as_ref() != Some(&offer) {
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

fn receive(offer: &WlDataOffer, connection: &Connection) -> Vec<PathBuf> {
    let Ok((mut reader, writer)) = std::io::pipe() else {
        return Vec::new();
    };
    offer.receive(URI_LIST.into(), std::os::fd::AsFd::as_fd(&writer));
    drop(writer);
    let _ = connection.flush();
    let mut text = String::new();
    let _ = reader.read_to_string(&mut text);
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| url::Url::parse(line).ok())
        .filter_map(|url| url.to_file_path().ok())
        .collect()
}

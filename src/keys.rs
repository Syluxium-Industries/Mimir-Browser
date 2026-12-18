// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use servo::{Key, KeyState, KeyboardEvent, Modifiers, NamedKey};
use winit::event::KeyEvent;
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey as WinitNamed};

pub fn to_servo(event: &KeyEvent, modifiers: ModifiersState) -> Option<KeyboardEvent> {
    let state = if event.state.is_pressed() { KeyState::Down } else { KeyState::Up };
    let key = match &event.logical_key {
        WinitKey::Character(text) => Key::Character(text.to_string()),
        WinitKey::Named(WinitNamed::Space) => Key::Character(" ".into()),
        WinitKey::Named(named) => Key::Named(named_key(*named)?),
        _ => return None,
    };
    let mut keyboard_event = KeyboardEvent::from_state_and_key(state, key);
    keyboard_event.event.modifiers = servo_modifiers(modifiers);
    keyboard_event.event.repeat = event.repeat;
    Some(keyboard_event)
}

pub fn with_control(character: &str) -> [KeyboardEvent; 2] {
    let make = |state| {
        let mut event = KeyboardEvent::from_state_and_key(state, Key::Character(character.into()));
        event.event.modifiers = Modifiers::CONTROL;
        event
    };
    [make(KeyState::Down), make(KeyState::Up)]
}

fn servo_modifiers(state: ModifiersState) -> Modifiers {
    let mut modifiers = Modifiers::empty();
    if state.shift_key() {
        modifiers |= Modifiers::SHIFT;
    }
    if state.control_key() {
        modifiers |= Modifiers::CONTROL;
    }
    if state.alt_key() {
        modifiers |= Modifiers::ALT;
    }
    if state.super_key() {
        modifiers |= Modifiers::META;
    }
    modifiers
}

fn named_key(named: WinitNamed) -> Option<NamedKey> {
    Some(match named {
        WinitNamed::Enter => NamedKey::Enter,
        WinitNamed::Tab => NamedKey::Tab,
        WinitNamed::Backspace => NamedKey::Backspace,
        WinitNamed::Delete => NamedKey::Delete,
        WinitNamed::Escape => NamedKey::Escape,
        WinitNamed::Insert => NamedKey::Insert,
        WinitNamed::ArrowLeft => NamedKey::ArrowLeft,
        WinitNamed::ArrowRight => NamedKey::ArrowRight,
        WinitNamed::ArrowUp => NamedKey::ArrowUp,
        WinitNamed::ArrowDown => NamedKey::ArrowDown,
        WinitNamed::Home => NamedKey::Home,
        WinitNamed::End => NamedKey::End,
        WinitNamed::PageUp => NamedKey::PageUp,
        WinitNamed::PageDown => NamedKey::PageDown,
        WinitNamed::Shift => NamedKey::Shift,
        WinitNamed::Control => NamedKey::Control,
        WinitNamed::Alt => NamedKey::Alt,
        WinitNamed::Super => NamedKey::Meta,
        WinitNamed::CapsLock => NamedKey::CapsLock,
        WinitNamed::F1 => NamedKey::F1,
        WinitNamed::F2 => NamedKey::F2,
        WinitNamed::F3 => NamedKey::F3,
        WinitNamed::F4 => NamedKey::F4,
        WinitNamed::F5 => NamedKey::F5,
        WinitNamed::F6 => NamedKey::F6,
        WinitNamed::F7 => NamedKey::F7,
        WinitNamed::F8 => NamedKey::F8,
        WinitNamed::F9 => NamedKey::F9,
        WinitNamed::F10 => NamedKey::F10,
        WinitNamed::F11 => NamedKey::F11,
        WinitNamed::F12 => NamedKey::F12,
        _ => return None,
    })
}

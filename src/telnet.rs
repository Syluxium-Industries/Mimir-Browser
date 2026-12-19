// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

pub const IAC: u8 = 255;
const DONT: u8 = 254;
const DO: u8 = 253;
const WONT: u8 = 252;
const WILL: u8 = 251;
const SB: u8 = 250;
const SE: u8 = 240;

pub const NOP: u8 = 241;
pub const BRK: u8 = 243;
pub const IP: u8 = 244;
pub const AO: u8 = 245;
pub const AYT: u8 = 246;
pub const EC: u8 = 247;
pub const EL: u8 = 248;
pub const GA: u8 = 249;

const BINARY: u8 = 0;
const ECHO: u8 = 1;
const SGA: u8 = 3;
const TTYPE: u8 = 24;
const NAWS: u8 = 31;

pub const COMMANDS: [(u8, &str, &str); 8] = [
    (BRK, "BRK", "Break"),
    (AYT, "AYT", "Are You There"),
    (IP, "IP", "Interrupt Process"),
    (AO, "AO", "Abort Output"),
    (EC, "EC", "Erase Character"),
    (EL, "EL", "Erase Line"),
    (GA, "GA", "Go Ahead"),
    (NOP, "NOP", "No Operation"),
];

pub const OPTIONS: [(u8, &str); 16] = [
    (0, "BINARY"),
    (1, "ECHO"),
    (3, "SUPPRESS-GO-AHEAD"),
    (5, "STATUS"),
    (6, "TIMING-MARK"),
    (24, "TERMINAL-TYPE"),
    (25, "END-OF-RECORD"),
    (31, "NAWS (window size)"),
    (32, "TERMINAL-SPEED"),
    (33, "TOGGLE-FLOW-CONTROL"),
    (34, "LINEMODE"),
    (35, "X-DISPLAY-LOCATION"),
    (36, "ENVIRON"),
    (39, "NEW-ENVIRON"),
    (42, "CHARSET"),
    (44, "COM-PORT-OPTION"),
];

pub fn option_name(option: u8) -> String {
    OPTIONS.iter().find(|(code, _)| *code == option).map(|(_, name)| name.to_string()).unwrap_or_else(|| format!("option {option}"))
}

fn command_name(command: u8) -> &'static str {
    match command {
        DO => "DO",
        DONT => "DONT",
        WILL => "WILL",
        WONT => "WONT",
        _ => "?",
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Config {
    pub terminal_type: String,
    pub naws: bool,
    pub ttype: bool,
    pub binary: bool,
    pub sga: bool,
    pub server_echo: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self { terminal_type: "XTERM-256COLOR".into(), naws: true, ttype: true, binary: false, sga: true, server_echo: true }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Data,
    Iac,
    Command(u8),
    Sub,
    SubIac,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct OptionState {
    pub local: bool,
    pub remote: bool,
}

pub struct Telnet {
    state: State,
    sub: Vec<u8>,
    local: [bool; 256],
    remote: [bool; 256],
    allow_local: [bool; 256],
    allow_remote: [bool; 256],
    pending_local: [bool; 256],
    pending_remote: [bool; 256],
    seen: [bool; 256],
    size: (u16, u16),
    last_cr: bool,
    terminal_type: Vec<u8>,
    pub notes: Vec<String>,
}

impl Telnet {
    pub fn with_config(cols: u16, rows: u16, config: &Config) -> Self {
        let mut telnet = Self {
            state: State::Data,
            sub: Vec::new(),
            local: [false; 256],
            remote: [false; 256],
            allow_local: [false; 256],
            allow_remote: [false; 256],
            pending_local: [false; 256],
            pending_remote: [false; 256],
            seen: [false; 256],
            size: (cols, rows),
            last_cr: false,
            terminal_type: config.terminal_type.trim().to_ascii_uppercase().into_bytes(),
            notes: Vec::new(),
        };
        if telnet.terminal_type.is_empty() {
            telnet.terminal_type = b"XTERM-256COLOR".to_vec();
        }
        telnet.allow_local[BINARY as usize] = config.binary;
        telnet.allow_local[SGA as usize] = config.sga;
        telnet.allow_local[TTYPE as usize] = config.ttype;
        telnet.allow_local[NAWS as usize] = config.naws;
        telnet.allow_remote[BINARY as usize] = config.binary;
        telnet.allow_remote[ECHO as usize] = config.server_echo;
        telnet.allow_remote[SGA as usize] = config.sga;
        telnet
    }

    pub fn start(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        if self.allow_remote[SGA as usize] {
            out.extend(self.request(false, SGA, true));
        }
        if self.allow_local[NAWS as usize] {
            out.extend(self.request(true, NAWS, true));
        }
        if self.allow_local[TTYPE as usize] {
            out.extend(self.request(true, TTYPE, true));
        }
        if self.allow_local[BINARY as usize] {
            out.extend(self.request(true, BINARY, true));
            out.extend(self.request(false, BINARY, true));
        }
        out
    }

    pub fn remote_echoes(&self) -> bool {
        self.remote[ECHO as usize]
    }

    pub fn options(&self) -> Vec<(u8, OptionState)> {
        (0..=255u8)
            .filter(|&option| self.seen[option as usize] || self.local[option as usize] || self.remote[option as usize])
            .map(|option| (option, OptionState { local: self.local[option as usize], remote: self.remote[option as usize] }))
            .collect()
    }

    fn note(&mut self, text: String) {
        self.notes.push(text);
    }

    pub fn command(&mut self, command: u8) -> Vec<u8> {
        let name = COMMANDS.iter().find(|(code, _, _)| *code == command).map(|(_, name, _)| *name).unwrap_or("?");
        self.note(format!("Sent IAC {name}"));
        vec![IAC, command]
    }

    pub fn request(&mut self, local: bool, option: u8, enable: bool) -> Vec<u8> {
        let index = option as usize;
        let command = match (local, enable) {
            (true, true) => WILL,
            (true, false) => WONT,
            (false, true) => DO,
            (false, false) => DONT,
        };
        let (allow, state, pending) = if local {
            (&mut self.allow_local, &mut self.local, &mut self.pending_local)
        } else {
            (&mut self.allow_remote, &mut self.remote, &mut self.pending_remote)
        };
        allow[index] = enable;
        if state[index] == enable {
            return Vec::new();
        }
        pending[index] = true;
        state[index] = enable;
        self.seen[index] = true;
        self.note(format!("Sent {} {}", command_name(command), option_name(option)));
        vec![IAC, command, option]
    }

    fn naws(&self) -> Vec<u8> {
        let mut out = vec![IAC, SB, NAWS];
        for value in [self.size.0, self.size.1] {
            for byte in value.to_be_bytes() {
                out.push(byte);
                if byte == IAC {
                    out.push(IAC);
                }
            }
        }
        out.extend_from_slice(&[IAC, SE]);
        out
    }

    pub fn resize(&mut self, cols: u16, rows: u16) -> Vec<u8> {
        self.size = (cols, rows);
        if self.local[NAWS as usize] { self.naws() } else { Vec::new() }
    }

    pub fn encode(&self, input: &[u8]) -> Vec<u8> {
        let binary = self.local[BINARY as usize];
        let mut out = Vec::with_capacity(input.len() + 4);
        for (index, &byte) in input.iter().enumerate() {
            match byte {
                IAC => out.extend_from_slice(&[IAC, IAC]),
                b'\r' if !binary && input.get(index + 1) != Some(&b'\n') => out.extend_from_slice(&[b'\r', 0]),
                _ => out.push(byte),
            }
        }
        out
    }

    fn negotiate(&mut self, command: u8, option: u8, reply: &mut Vec<u8>) {
        let index = option as usize;
        self.seen[index] = true;
        let start = reply.len();
        match command {
            DO | DONT => {
                let wanted = command == DO;
                if self.pending_local[index] {
                    self.pending_local[index] = false;
                    self.local[index] = wanted;
                } else if wanted {
                    if self.allow_local[index] {
                        if !self.local[index] {
                            self.local[index] = true;
                            reply.extend_from_slice(&[IAC, WILL, option]);
                        }
                    } else {
                        reply.extend_from_slice(&[IAC, WONT, option]);
                    }
                } else if self.local[index] {
                    self.local[index] = false;
                    reply.extend_from_slice(&[IAC, WONT, option]);
                }
            },
            WILL | WONT => {
                let wanted = command == WILL;
                if self.pending_remote[index] {
                    self.pending_remote[index] = false;
                    self.remote[index] = wanted;
                } else if wanted {
                    if self.allow_remote[index] {
                        if !self.remote[index] {
                            self.remote[index] = true;
                            reply.extend_from_slice(&[IAC, DO, option]);
                        }
                    } else {
                        reply.extend_from_slice(&[IAC, DONT, option]);
                    }
                } else if self.remote[index] {
                    self.remote[index] = false;
                    reply.extend_from_slice(&[IAC, DONT, option]);
                }
            },
            _ => {},
        }
        let answer = if reply.len() > start { format!(", answered {}", command_name(reply[start + 1])) } else { String::new() };
        if command == DO && option == NAWS && self.local[index] {
            reply.extend(self.naws());
        }
        self.note(format!("Server: {} {}{answer}", command_name(command), option_name(option)));
    }

    fn subnegotiation(&mut self, reply: &mut Vec<u8>) {
        if self.sub.first() == Some(&TTYPE) && self.sub.get(1) == Some(&1) {
            reply.extend_from_slice(&[IAC, SB, TTYPE, 0]);
            let kind = self.terminal_type.clone();
            reply.extend_from_slice(&kind);
            reply.extend_from_slice(&[IAC, SE]);
            self.note(format!("Server asked for the terminal type, sent {}", String::from_utf8_lossy(&kind)));
        } else if let Some(&option) = self.sub.first() {
            self.note(format!("Server: subnegotiation for {}", option_name(option)));
        }
        self.sub.clear();
    }

    pub fn receive(&mut self, input: &[u8], data: &mut Vec<u8>, reply: &mut Vec<u8>) {
        for &byte in input {
            self.state = match self.state {
                State::Data => {
                    if byte == IAC {
                        State::Iac
                    } else {
                        let skip = self.last_cr && byte == 0 && !self.remote[BINARY as usize];
                        self.last_cr = byte == b'\r';
                        if !skip {
                            data.push(byte);
                        }
                        State::Data
                    }
                },
                State::Iac => match byte {
                    IAC => {
                        data.push(IAC);
                        State::Data
                    },
                    DO | DONT | WILL | WONT => State::Command(byte),
                    SB => {
                        self.sub.clear();
                        State::Sub
                    },
                    _ => State::Data,
                },
                State::Command(command) => {
                    self.negotiate(command, byte, reply);
                    State::Data
                },
                State::Sub => {
                    if byte == IAC {
                        State::SubIac
                    } else {
                        if self.sub.len() < 1024 {
                            self.sub.push(byte);
                        }
                        State::Sub
                    }
                },
                State::SubIac => match byte {
                    SE => {
                        self.subnegotiation(reply);
                        State::Data
                    },
                    IAC => {
                        self.sub.push(IAC);
                        State::Sub
                    },
                    _ => State::Sub,
                },
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiates() {
        let mut telnet = Telnet::with_config(80, 24, &Config::default());
        let hello = telnet.start();
        assert_eq!(hello[..3], [IAC, DO, SGA]);
        let mut data = Vec::new();
        let mut reply = Vec::new();
        telnet.receive(&[IAC, WILL, SGA, IAC, DO, NAWS, IAC, WILL, ECHO, b'h', b'i', IAC, SB, TTYPE, 1, IAC, SE, IAC, DO, 39], &mut data, &mut reply);
        assert_eq!(data, b"hi");
        assert!(telnet.remote_echoes());
        let mut expected = vec![IAC, SB, NAWS, 0, 80, 0, 24, IAC, SE, IAC, DO, ECHO, IAC, SB, TTYPE, 0];
        expected.extend_from_slice(b"XTERM-256COLOR");
        expected.extend_from_slice(&[IAC, SE, IAC, WONT, 39]);
        assert_eq!(reply, expected);
        assert_eq!(telnet.encode(&[b'a', IAC, b'\r', b'\n', b'\r']), vec![b'a', IAC, IAC, b'\r', b'\n', b'\r', 0]);
        assert_eq!(telnet.request(false, ECHO, false), vec![IAC, DONT, ECHO]);
        let mut reply = Vec::new();
        telnet.receive(&[IAC, WONT, ECHO], &mut data, &mut reply);
        assert!(reply.is_empty());
        assert!(!telnet.remote_echoes());
        assert_eq!(telnet.command(AYT), vec![IAC, AYT]);
    }
}

// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

const IAC: u8 = 255;
const DONT: u8 = 254;
const DO: u8 = 253;
const WONT: u8 = 252;
const WILL: u8 = 251;
const SB: u8 = 250;
const SE: u8 = 240;

const BINARY: u8 = 0;
const ECHO: u8 = 1;
const SGA: u8 = 3;
const TTYPE: u8 = 24;
const NAWS: u8 = 31;

const TERMINAL_TYPE: &[u8] = b"XTERM-256COLOR";

#[derive(Clone, Copy, PartialEq)]
enum State {
    Data,
    Iac,
    Command(u8),
    Sub,
    SubIac,
}

pub struct Telnet {
    state: State,
    sub: Vec<u8>,
    local: [bool; 256],
    remote: [bool; 256],
    size: (u16, u16),
    last_cr: bool,
}

impl Telnet {
    pub fn new(cols: u16, rows: u16) -> Self {
        Self { state: State::Data, sub: Vec::new(), local: [false; 256], remote: [false; 256], size: (cols, rows), last_cr: false }
    }

    pub fn start(&mut self) -> Vec<u8> {
        self.remote[SGA as usize] = true;
        self.local[NAWS as usize] = true;
        self.local[TTYPE as usize] = true;
        vec![IAC, DO, SGA, IAC, WILL, NAWS, IAC, WILL, TTYPE]
    }

    pub fn remote_echoes(&self) -> bool {
        self.remote[ECHO as usize]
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
        for &byte in input {
            match byte {
                IAC => out.extend_from_slice(&[IAC, IAC]),
                b'\r' if !binary => out.extend_from_slice(b"\r\n"),
                _ => out.push(byte),
            }
        }
        out
    }

    fn negotiate(&mut self, command: u8, option: u8, reply: &mut Vec<u8>) {
        let index = option as usize;
        match command {
            DO => {
                if matches!(option, BINARY | SGA | TTYPE | NAWS) {
                    if !self.local[index] {
                        self.local[index] = true;
                        reply.extend_from_slice(&[IAC, WILL, option]);
                    }
                    if option == NAWS {
                        reply.extend(self.naws());
                    }
                } else {
                    reply.extend_from_slice(&[IAC, WONT, option]);
                }
            },
            DONT => {
                if self.local[index] {
                    self.local[index] = false;
                    reply.extend_from_slice(&[IAC, WONT, option]);
                }
            },
            WILL => {
                if matches!(option, BINARY | ECHO | SGA) {
                    if !self.remote[index] {
                        self.remote[index] = true;
                        reply.extend_from_slice(&[IAC, DO, option]);
                    }
                } else {
                    reply.extend_from_slice(&[IAC, DONT, option]);
                }
            },
            WONT => {
                if self.remote[index] {
                    self.remote[index] = false;
                    reply.extend_from_slice(&[IAC, DONT, option]);
                }
            },
            _ => {},
        }
    }

    fn subnegotiation(&mut self, reply: &mut Vec<u8>) {
        if self.sub.first() == Some(&TTYPE) && self.sub.get(1) == Some(&1) {
            reply.extend_from_slice(&[IAC, SB, TTYPE, 0]);
            reply.extend_from_slice(TERMINAL_TYPE);
            reply.extend_from_slice(&[IAC, SE]);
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
        let mut telnet = Telnet::new(80, 24);
        let _ = telnet.start();
        let mut data = Vec::new();
        let mut reply = Vec::new();
        telnet.receive(&[IAC, WILL, ECHO, b'h', b'i', IAC, DO, NAWS, IAC, SB, TTYPE, 1, IAC, SE, IAC, DO, 39], &mut data, &mut reply);
        assert_eq!(data, b"hi");
        assert!(telnet.remote_echoes());
        let mut expected = vec![IAC, DO, ECHO, IAC, SB, NAWS, 0, 80, 0, 24, IAC, SE, IAC, SB, TTYPE, 0];
        expected.extend_from_slice(TERMINAL_TYPE);
        expected.extend_from_slice(&[IAC, SE, IAC, WONT, 39]);
        assert_eq!(reply, expected);
        assert_eq!(telnet.encode(&[b'a', IAC, b'\r']), vec![b'a', IAC, IAC, b'\r', b'\n']);
    }
}

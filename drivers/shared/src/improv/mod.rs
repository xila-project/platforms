//! Bounded Improv Wi-Fi serial framing and terminal input filtering.

use device::wifi::{WifiAuthentication, WifiClientConfiguration};

mod input;

pub use input::Input;

const HEADER: &[u8; 6] = b"IMPROV";
const VERSION: u8 = 1;
const RPC_COMMAND: u8 = 3;
const RPC_RESULT: u8 = 4;
const MAXIMUM_COMMAND_LENGTH: usize = 2 + 1 + 32 + 1 + 64;
const MAXIMUM_RESULT_LENGTH: usize = 100;

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum State {
    Stopped = 0,
    Ready = 2,
    Provisioning = 3,
    Provisioned = 4,
}

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum Error {
    None = 0,
    Invalid = 1,
    Unknown = 2,
    UnableToConnect = 3,
}

pub enum Command {
    Configure(WifiClientConfiguration),
    State,
    Information,
    Scan,
    Invalid,
    Unknown,
}

/// Route text to the terminal and whole protocol frames to the responder.
pub struct Filter {
    data: [u8; MAXIMUM_COMMAND_LENGTH],
    received: u16,
    version: u8,
    kind: u8,
    length: u8,
    checksum: u8,
    skip_newline: bool,
}

impl Default for Filter {
    fn default() -> Self {
        Self::new()
    }
}

impl Filter {
    pub const fn new() -> Self {
        Self {
            data: [0; MAXIMUM_COMMAND_LENGTH],
            received: 0,
            version: 0,
            kind: 0,
            length: 0,
            checksum: 0,
            skip_newline: false,
        }
    }

    pub fn in_progress(&self) -> bool {
        self.received != 0
    }

    /// Release a partial text prefix. Drop the contents of an incomplete frame.
    pub fn expire(&mut self, mut terminal: impl FnMut(u8)) {
        let received = usize::from(self.received);
        if received <= HEADER.len() {
            for &byte in &HEADER[..received] {
                terminal(byte);
            }
        } else {
            self.clear_data(received.saturating_sub(HEADER.len() + 3));
        }
        self.received = 0;
    }

    fn clear_data(&mut self, length: usize) {
        for stored in &mut self.data[..length.min(MAXIMUM_COMMAND_LENGTH)] {
            // SAFETY: Each reference identifies a live byte of the credential buffer.
            unsafe { core::ptr::write_volatile(stored, 0) };
        }
    }

    pub fn feed(&mut self, byte: u8, mut terminal: impl FnMut(u8), command: impl FnOnce(Command)) {
        if core::mem::take(&mut self.skip_newline) && byte == b'\n' {
            return;
        }
        let received = usize::from(self.received);
        if received < HEADER.len()
            || (received == HEADER.len()
                && (byte.is_ascii_graphic() || matches!(byte, b' ' | b'\r' | b'\n' | b'\t')))
        {
            if HEADER.get(received) == Some(&byte) {
                self.received += 1;
            } else {
                for &held in &HEADER[..received] {
                    terminal(held);
                }
                self.received = u16::from(byte == HEADER[0]);
                if self.received == 0 {
                    terminal(byte);
                }
            }
            return;
        }
        match received - HEADER.len() {
            0 => {
                self.version = byte;
                self.checksum = HEADER.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte));
            }
            1 => self.kind = byte,
            2 => self.length = byte,
            offset => {
                let index = offset - 3;
                let length = usize::from(self.length);
                if index == length {
                    let parsed = if byte == self.checksum
                        && self.version == VERSION
                        && self.kind == RPC_COMMAND
                    {
                        self.data.get(..length).map_or(Command::Invalid, parse)
                    } else {
                        Command::Invalid
                    };
                    self.clear_data(length);
                    self.received = 0;
                    self.skip_newline = true;
                    command(parsed);
                    return;
                }
                if let Some(stored) = self.data.get_mut(index) {
                    *stored = byte;
                }
            }
        }
        self.checksum = self.checksum.wrapping_add(byte);
        self.received += 1;
    }
}

fn parse(data: &[u8]) -> Command {
    let [identifier, length, arguments @ ..] = data else {
        return Command::Invalid;
    };
    if usize::from(*length) != arguments.len() {
        return Command::Invalid;
    }
    match (identifier, arguments) {
        (1, [name_length, fields @ ..]) => {
            let Some((name, [password_length, password @ ..])) =
                fields.split_at_checked(usize::from(*name_length))
            else {
                return Command::Invalid;
            };
            if usize::from(*password_length) != password.len()
                || core::str::from_utf8(name).is_err()
                || name.iter().any(|byte| matches!(byte, 0 | b'\r' | b'\n'))
            {
                return Command::Invalid;
            }
            let authentication = if password.is_empty() {
                WifiAuthentication::OPEN
            } else {
                WifiAuthentication::WPA2_PERSONAL
            };
            match WifiClientConfiguration::new(name, authentication, password) {
                Ok(configuration) => Command::Configure(configuration),
                Err(_) => Command::Invalid,
            }
        }
        (2, []) => Command::State,
        (3, []) => Command::Information,
        (4, []) => Command::Scan,
        (1..=4, _) => Command::Invalid,
        _ => Command::Unknown,
    }
}

/// A complete reply, including the checksum and serial line terminator.
pub struct Packet {
    bytes: [u8; MAXIMUM_RESULT_LENGTH + 11],
    length: usize,
}

impl Packet {
    fn new(kind: u8, data: &[u8]) -> Self {
        let mut bytes = [0; MAXIMUM_RESULT_LENGTH + 11];
        bytes[..HEADER.len()].copy_from_slice(HEADER);
        bytes[6] = VERSION;
        bytes[7] = kind;
        bytes[8] = data.len() as u8;
        let end = 9 + data.len();
        bytes[9..end].copy_from_slice(data);
        bytes[end] = bytes[..end]
            .iter()
            .fold(0u8, |sum, &byte| sum.wrapping_add(byte));
        bytes[end + 1] = b'\n';
        Self {
            bytes,
            length: end + 2,
        }
    }

    pub fn state(state: State) -> Self {
        Self::new(1, &[state as u8])
    }

    pub fn error(error: Error) -> Self {
        Self::new(2, &[error as u8])
    }

    /// A provisioned device returns an empty result for a state request.
    pub fn current_state_result() -> Self {
        Self::new(RPC_RESULT, &[2, 0])
    }

    pub fn result(identifier: u8, entries: &[&[u8]]) -> Option<Self> {
        let mut data = [0; MAXIMUM_RESULT_LENGTH];
        data[0] = identifier;
        let mut end = 2;
        for entry in entries {
            let length = u8::try_from(entry.len()).ok()?;
            *data.get_mut(end)? = length;
            end += 1;
            data.get_mut(end..end + entry.len())?.copy_from_slice(entry);
            end += entry.len();
        }
        data[1] = (end - 2) as u8;
        Some(Self::new(RPC_RESULT, &data[..end]))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }
}

#[cfg(test)]
mod tests;

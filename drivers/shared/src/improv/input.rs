//! Console input state that the receive path and the responder share.

use core::mem::MaybeUninit;

use super::{Command, Filter};

/// The filter, the deadline of an incomplete frame and a slot for one command.
pub struct Input<Time> {
    filter: Filter,
    deadline: Option<Time>,
    command: MaybeUninit<Command>,
    command_pending: bool,
}

impl<Time> Input<Time> {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Self {
        Self {
            filter: Filter::new(),
            deadline: None,
            command: MaybeUninit::uninit(),
            command_pending: false,
        }
    }
}

impl<Time: Copy + Ord> Input<Time> {
    fn expire(&mut self, now: Time, terminal: impl FnMut(u8)) {
        if self.deadline.is_some_and(|deadline| now >= deadline) {
            self.filter.expire(terminal);
            self.deadline = None;
        }
    }

    /// Filters and clears the received bytes. `deadline` is the end of the
    /// time for a frame that stays incomplete after these bytes. Returns
    /// `true` if the responder must wake: a command is ready, or it has a
    /// first deadline to wait for. A command that arrives while another one
    /// is pending is dropped.
    pub fn accept(
        &mut self,
        bytes: &mut [u8],
        now: Time,
        deadline: Time,
        mut terminal: impl FnMut(u8),
    ) -> bool {
        self.expire(now, &mut terminal);
        let was_idle = self.deadline.is_none();
        let Self {
            filter,
            command,
            command_pending,
            ..
        } = self;
        let mut queued = false;
        for stored in bytes {
            let byte = *stored;
            // SAFETY: Clear the receive buffer before processing the next byte.
            unsafe { core::ptr::write_volatile(stored, 0) };
            filter.feed(byte, &mut terminal, |incoming| {
                if !*command_pending {
                    command.write(incoming);
                    *command_pending = true;
                    queued = true;
                }
            });
        }
        self.deadline = self.filter.in_progress().then_some(deadline);
        queued || (was_idle && self.deadline.is_some())
    }

    /// Expires an incomplete frame, then takes the pending command. Returns
    /// also the deadline that the responder must wait for.
    pub fn poll(
        &mut self,
        now: impl FnOnce() -> Time,
        terminal: impl FnMut(u8),
    ) -> (Option<Command>, Option<Time>) {
        if self.deadline.is_some() {
            self.expire(now(), terminal);
        }
        (self.take_command(), self.deadline)
    }

    fn take_command(&mut self) -> Option<Command> {
        if !self.command_pending {
            return None;
        }
        // SAFETY: A pending slot contains an initialized command. The exclusive
        // reference excludes readers and writers until the moved slot is wiped.
        let command = unsafe { self.command.assume_init_read() };
        let bytes = self.command.as_mut_ptr().cast::<u8>();
        for index in 0..size_of::<Command>() {
            // SAFETY: The slot is now uninitialized and index is within it.
            unsafe { bytes.add(index).write_volatile(0) };
        }
        self.command_pending = false;
        Some(command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::improv::Packet;

    fn accept(input: &mut Input<u32>, bytes: &[u8], now: u32) -> (bool, std::vec::Vec<u8>) {
        let mut terminal = std::vec::Vec::new();
        let mut bytes = bytes.to_vec();
        let wake = input.accept(&mut bytes, now, now + 10, |byte| terminal.push(byte));
        assert!(bytes.iter().all(|&byte| byte == 0));
        (wake, terminal)
    }

    #[test]
    fn first_partial_byte_wakes_the_responder_for_the_deadline() {
        let mut input = Input::new();
        assert!(!accept(&mut input, b"x", 0).0);
        assert!(accept(&mut input, b"I", 0).0);
        // The responder already waits for an earlier deadline.
        assert!(!accept(&mut input, b"M", 5).0);

        let mut terminal = std::vec::Vec::new();
        let (command, deadline) = input.poll(|| 10, |byte| terminal.push(byte));
        assert!(command.is_none());
        assert_eq!(deadline, Some(15));
        assert!(terminal.is_empty());

        let (_, deadline) = input.poll(|| 15, |byte| terminal.push(byte));
        assert_eq!(deadline, None);
        assert_eq!(terminal, b"IM");
    }

    #[test]
    fn taking_a_command_wipes_the_slot() {
        let mut input = Input::new();
        // A WPA2 passphrase has at least 8 characters.
        let frame = Packet::new(3, b"\x01\x0b\x01x\x08password");
        assert!(accept(&mut input, frame.as_bytes(), 0).0);

        let (command, _) = input.poll(|| 0, |_| panic!("unexpected terminal byte"));
        assert!(matches!(command, Some(Command::Configure(_))));
        // SAFETY: `take_command` wrote a zero to each byte of the slot.
        let slot = unsafe {
            core::slice::from_raw_parts(input.command.as_ptr().cast::<u8>(), size_of::<Command>())
        };
        assert!(slot.iter().all(|&byte| byte == 0));
        assert!(input.poll(|| 0, |_| {}).0.is_none());
    }
}

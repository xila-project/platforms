pub(super) const DUTY_BITS: u8 = 10;
pub(super) const MAXIMUM_DUTY: u16 = 1 << DUTY_BITS;

pub(super) const fn hardware_duty(duty: u16) -> Option<u16> {
    if duty <= MAXIMUM_DUTY {
        Some(duty)
    } else {
        None
    }
}

#[derive(Default)]
pub(super) struct Reservation(bool);

impl Reservation {
    pub(super) fn acquire(&mut self) -> bool {
        !core::mem::replace(&mut self.0, true)
    }

    pub(super) fn release(&mut self) {
        self.0 = false;
    }
}

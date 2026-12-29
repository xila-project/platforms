use core::{
    ptr::NonNull,
    slice,
    sync::atomic::{Ordering, fence},
};
use embassy_nrf::{
    Peri,
    gpio::{Flex, OutputDrive, Pin, Port, Pull},
    pac::{
        shared::regs::Psel,
        twim::{Twim, vals},
    },
    twim::Instance,
};
use embassy_time::{Duration, Instant};
use embedded_hal::i2c::{ErrorType, I2c, Operation, SevenBitAddress, TenBitAddress};
use peripherals::i2c::{BusConfig, Capabilities, Error, I2cController, NoAcknowledge};
use shared::{TryMutex, TryMutexGuard};

use super::super::logic::{
    I2C_MAX_FREQUENCY_HZ, I2cFrequency, I2cPhase, i2c_buffer_lengths, i2c_frequency,
};

const STRETCH_TIMEOUT: Duration = Duration::from_millis(25);
const STOP_TIMEOUT: Duration = Duration::from_millis(1);

mod instance {
    use embassy_nrf::{
        pac::{self, twim::Twim},
        peripherals::{TWISPI0, TWISPI1},
    };

    pub trait Registers {
        fn registers() -> Twim;
    }

    impl Registers for TWISPI0 {
        fn registers() -> Twim {
            pac::TWIM0
        }
    }

    impl Registers for TWISPI1 {
        fn registers() -> Twim {
            pac::TWIM1
        }
    }
}

/// Seven-bit I2C controller. It owns the peripheral and both bus pins.
pub struct NordicI2c(TryMutex<Controller>);

impl NordicI2c {
    /// Reserves a RAM buffer for EasyDMA for the lifetime of the board.
    pub fn new<T: Instance + instance::Registers>(
        _peripheral: Peri<'static, T>,
        data: Peri<'static, impl Pin>,
        clock: Peri<'static, impl Pin>,
        buffer: &'static mut [u8],
    ) -> Self {
        let registers = T::registers();
        registers
            .enable()
            .write(|value| value.set_enable(vals::Enable::Disabled));
        registers.intenclr().write(|value| value.0 = u32::MAX);
        registers.psel().sda().write_value(pin_selection(&*data));
        registers.psel().scl().write_value(pin_selection(&*clock));

        let mut controller = Controller {
            registers,
            data: Flex::new(data),
            clock: Flex::new(clock),
            buffer: NonNull::from(buffer),
            active: false,
        };
        controller.configure_lines();
        controller.enable(true);
        Self(TryMutex::new(controller))
    }
}

fn pin_selection(pin: &impl Pin) -> Psel {
    let mut selection = Psel(0);
    selection.set_pin(pin.pin());
    selection.set_port(pin.port() == Port::Port1);
    selection
}

impl I2cController for NordicI2c {
    type Bus<'a> = NordicI2cBus<'a>;

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            ten_bit: false,
            max_frequency_hz: I2C_MAX_FREQUENCY_HZ,
        }
    }

    fn open(&self, configuration: BusConfig) -> Result<Self::Bus<'_>, Error> {
        let frequency = match i2c_frequency(configuration.frequency_hz)? {
            I2cFrequency::Kilohertz100 => vals::Frequency::K100,
            I2cFrequency::Kilohertz250 => vals::Frequency::K250,
            // Nordic anomaly 219 gives this value for Fast-mode timing.
            I2cFrequency::Kilohertz390 => vals::Frequency::from_bits(0x0620_0000),
        };
        let mut controller = self.0.try_lock().ok_or(Error::Busy)?;
        controller.finish_stop()?;
        controller
            .registers
            .frequency()
            .write(|value| value.set_frequency(frequency));
        Ok(NordicI2cBus {
            controller,
            byte_microseconds: 9_000_000u32.div_ceil(configuration.frequency_hz),
        })
    }
}

pub struct NordicI2cBus<'a> {
    controller: TryMutexGuard<'a, Controller>,
    byte_microseconds: u32,
}

impl ErrorType for NordicI2cBus<'_> {
    type Error = Error;
}

impl I2c<SevenBitAddress> for NordicI2cBus<'_> {
    fn transaction(
        &mut self,
        address: SevenBitAddress,
        operations: &mut [Operation<'_>],
    ) -> Result<(), Error> {
        let controller = &mut *self.controller;
        if matches!(operations, [Operation::Write(bytes)] if bytes.is_empty()) {
            if !(0x08..=0x77).contains(&address) {
                return Err(Error::Unsupported);
            }
            controller.finish_stop()?;
            controller.clear_bus()?;
            return controller.probe(address);
        }

        let (receive, transmit) = i2c_buffer_lengths(address, operations)?;
        if receive + transmit > controller.buffer.len() {
            return Err(Error::Unsupported);
        }
        controller.finish_stop()?;
        controller.clear_bus()?;
        let buffer = controller.buffer.cast::<u8>().as_ptr();
        controller
            .registers
            .address()
            .write(|value| value.set_address(address));

        // SAFETY: the permanent DMA buffer has disjoint areas for the largest
        // receive and transmit runs. It cannot be reused until STOPPED.
        let result = unsafe {
            controller.run(
                operations,
                buffer,
                buffer.add(receive),
                self.byte_microseconds,
            )
        };
        if result.is_err() {
            controller.request_stop();
        }
        let stopped = controller.finish_stop();
        result.and(stopped)
    }
}

impl I2c<TenBitAddress> for NordicI2cBus<'_> {
    fn transaction(&mut self, _: TenBitAddress, _: &mut [Operation<'_>]) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
}

struct Controller {
    registers: Twim,
    data: Flex<'static>,
    clock: Flex<'static>,
    buffer: NonNull<[u8]>,
    active: bool,
}

// SAFETY: the controller owns the permanent RAM buffer. The mutex guard
// serializes register and buffer access, including between threads.
unsafe impl Send for Controller {}

impl Controller {
    fn enable(&self, enabled: bool) {
        self.registers.enable().write(|value| {
            value.set_enable(if enabled {
                vals::Enable::Enabled
            } else {
                vals::Enable::Disabled
            });
        });
    }

    fn configure_lines(&mut self) {
        for pin in [&mut self.data, &mut self.clock] {
            pin.set_high();
            pin.set_as_input_output(Pull::None, OutputDrive::Standard0Disconnect1);
        }
    }

    fn clear_bus(&mut self) -> Result<(), Error> {
        if self.clock.is_high() && self.data.is_high() {
            return Ok(());
        }
        self.enable(false);
        let result = self.clear_lines();
        self.enable(true);
        result
    }

    fn clear_lines(&mut self) -> Result<(), Error> {
        self.wait_for_clock()?;
        for _ in 0..9 {
            if self.data.is_high() {
                break;
            }
            self.clock.set_low();
            line_delay();
            self.clock.set_high();
            self.wait_for_clock()?;
            line_delay();
        }
        // Generate a STOP even if the target releases SDA on the last clock.
        self.stop_lines()
    }

    fn stop_lines(&mut self) -> Result<(), Error> {
        self.clock.set_low();
        self.data.set_low();
        line_delay();
        self.clock.set_high();
        let result = self.wait_for_clock();
        line_delay();
        self.data.set_high();
        line_delay();
        result?;
        if self.data.is_low() {
            return Err(Error::Bus);
        }
        Ok(())
    }

    fn probe(&mut self, address: u8) -> Result<(), Error> {
        // TWIM does not generate LASTTX for an empty write. Send the address
        // through open-drain GPIO, where the ninth clock gives the ACK directly.
        self.enable(false);
        let result = self.send_probe_address(address);
        let stopped = if result == Err(Error::ArbitrationLoss) {
            // Both lines are released. Leave the bus to the other controller.
            Ok(())
        } else {
            self.stop_lines()
        };
        self.enable(true);
        result.and(stopped)
    }

    fn send_probe_address(&mut self, address: u8) -> Result<(), Error> {
        self.data.set_low();
        line_delay();
        let address_byte = address << 1;
        for bit in (0..8).rev() {
            self.clock.set_low();
            let released = address_byte & (1 << bit) != 0;
            if released {
                self.data.set_high();
            } else {
                self.data.set_low();
            }
            line_delay();
            self.clock.set_high();
            self.wait_for_clock()?;
            if released && self.data.is_low() {
                return Err(Error::ArbitrationLoss);
            }
            line_delay();
        }

        self.clock.set_low();
        self.data.set_high();
        line_delay();
        self.clock.set_high();
        self.wait_for_clock()?;
        line_delay();
        if self.data.is_high() {
            return Err(Error::NoAcknowledge(NoAcknowledge::Address));
        }
        Ok(())
    }

    fn wait_for_clock(&self) -> Result<(), Error> {
        let deadline = Instant::now() + STOP_TIMEOUT;
        while self.clock.is_low() {
            if Instant::now() >= deadline {
                return Err(Error::Timeout);
            }
        }
        Ok(())
    }

    /// The pointers must provide disjoint areas large enough for each phase.
    unsafe fn run(
        &mut self,
        mut operations: &mut [Operation<'_>],
        receive: *mut u8,
        transmit: *mut u8,
        byte_microseconds: u32,
    ) -> Result<(), Error> {
        let registers = self.registers;
        let mut resume = false;
        while !operations.is_empty() {
            let phase = I2cPhase::next(operations);
            let (current, rest) = operations.split_at_mut(phase.operation_count());
            let (reads, writes) = current.split_at_mut(phase.receive_count);
            let stop = rest.is_empty();
            let read = !reads.is_empty();
            let write = !writes.is_empty();
            registers.events_error().write_value(0);
            registers.errorsrc().write(|value| {
                value.set_anack(true);
                value.set_dnack(true);
                value.set_overrun(true);
            });
            registers.events_stopped().write_value(0);
            registers.events_suspended().write_value(0);

            if read {
                let dma = registers.dma().rx();
                dma.ptr().write_value(receive as u32);
                dma.maxcnt()
                    .write(|value| value.set_maxcnt(phase.receive_length as _));
            }
            if write {
                // SAFETY: the previous phase finished and this area holds the entire write.
                let mut staging =
                    unsafe { slice::from_raw_parts_mut(transmit, phase.transmit_length) };
                for operation in writes {
                    if let Operation::Write(bytes) = operation {
                        let (destination, rest) = staging.split_at_mut(bytes.len());
                        destination.copy_from_slice(bytes);
                        staging = rest;
                    }
                }
                let dma = registers.dma().tx();
                dma.ptr().write_value(transmit as u32);
                dma.maxcnt()
                    .write(|value| value.set_maxcnt(phase.transmit_length as _));
            }
            registers.shorts().write(|value| {
                value.set_lastrx_dma_tx_start(read && write);
                value.set_lastrx_stop(read && !write);
                value.set_lasttx_stop(write && stop);
                value.set_lasttx_suspend(write && !stop);
            });

            // Nordic's double repeated START sequence arms the next operation
            // while suspended. RESUME then starts that phase on the bus.
            self.active = true;
            fence(Ordering::SeqCst);
            if read {
                registers.tasks_dma().rx().start().write_value(1);
            } else {
                registers.tasks_dma().tx().start().write_value(1);
            }
            if resume {
                registers.tasks_resume().write_value(1);
            }

            let bytes = (phase.receive_length + phase.transmit_length + 2) as u32;
            let deadline = Instant::now()
                + STRETCH_TIMEOUT
                + Duration::from_micros(u64::from(bytes * byte_microseconds));
            self.wait_for_phase(stop, deadline)?;
            fence(Ordering::SeqCst);

            if write && registers.dma().tx().amount().read().0 != phase.transmit_length as u32 {
                return Err(Error::Bus);
            }
            if read {
                if registers.dma().rx().amount().read().0 != phase.receive_length as u32 {
                    return Err(Error::Bus);
                }
                // SAFETY: a following write or STOP has completed the receive.
                let mut staging = unsafe { slice::from_raw_parts(receive, phase.receive_length) };
                for operation in reads {
                    if let Operation::Read(bytes) = operation {
                        let (source, rest) = staging.split_at(bytes.len());
                        bytes.copy_from_slice(source);
                        staging = rest;
                    }
                }
            }
            operations = rest;
            resume = true;
        }
        Ok(())
    }

    fn wait_for_phase(&self, stop: bool, deadline: Instant) -> Result<(), Error> {
        let registers = self.registers;
        loop {
            if registers.events_error().read() != 0 {
                return Err(self.transfer_error().unwrap_or(Error::Bus));
            }
            let stopped = registers.events_stopped().read() != 0;
            if stopped || (!stop && registers.events_suspended().read() != 0) {
                // A NACK can arrive between the ERROR and completion reads.
                if let Some(error) = self.transfer_error() {
                    return Err(error);
                }
                return if stopped == stop {
                    Ok(())
                } else {
                    Err(Error::Bus)
                };
            }
            if Instant::now() >= deadline {
                return Err(Error::Timeout);
            }
        }
    }

    fn transfer_error(&self) -> Option<Error> {
        let errors = self.registers.errorsrc().read();
        if errors.anack() {
            Some(Error::NoAcknowledge(NoAcknowledge::Address))
        } else if errors.dnack() {
            Some(Error::NoAcknowledge(NoAcknowledge::Data))
        } else if errors.overrun() {
            Some(Error::Bus)
        } else {
            None
        }
    }

    fn request_stop(&self) {
        let registers = self.registers;
        if self.active && registers.events_stopped().read() == 0 {
            registers.shorts().write_value(Default::default());
            registers.events_suspended().write_value(0);
            registers.tasks_resume().write_value(1);
            registers.tasks_stop().write_value(1);
        }
    }

    fn finish_stop(&mut self) -> Result<(), Error> {
        if self.active {
            let deadline = Instant::now() + STOP_TIMEOUT;
            while self.registers.events_stopped().read() == 0 {
                if Instant::now() >= deadline {
                    return Err(Error::Timeout);
                }
                // SUSPEND can take effect after the first STOP request.
                if self.registers.events_suspended().read() != 0 {
                    self.request_stop();
                }
            }
            fence(Ordering::SeqCst);
            self.active = false;
        }
        Ok(())
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        if self.finish_stop().is_ok() {
            self.enable(false);
        }
    }
}

fn line_delay() {
    // The nRF52840 runs at 64 MHz. Five microseconds meets Standard-mode timing.
    cortex_m::asm::delay(320);
}

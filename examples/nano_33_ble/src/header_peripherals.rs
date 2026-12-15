//! Peripheral assignments for the Arduino Nano 33 BLE header.

extern crate alloc;

use alloc::boxed::Box;
use drivers_nordic::peripherals::{
    NordicAdc, NordicI2c, NordicPwm, NordicSpi, NordicUart, NordicUartWakers,
};
use embassy_nrf::{
    Peri, bind_interrupts, buffered_uarte,
    gpio::{Level, Output, OutputDrive},
    peripherals as hardware, saadc, spim, twim, uarte,
};
use peripherals::{i2c::BusConfig, pwm::ChannelId, spi::DeviceConfig};
use xila::{io_error, task, virtual_file_system::VirtualFileSystem};

bind_interrupts!(struct Interrupts {
    TWISPI0 => twim::InterruptHandler<hardware::TWISPI0>;
    SPI2 => spim::InterruptHandler<hardware::SPI2>;
    UARTE1 => buffered_uarte::InterruptHandler<hardware::UARTE1>;
    SAADC => saadc::InterruptHandler;
});

const I2C_COPY_LENGTH: usize = 64;
const UART_RECEIVE_LENGTH: usize = 128;
const UART_TRANSMIT_LENGTH: usize = 64;
static UART_WAKERS: NordicUartWakers = NordicUartWakers::new();

pub struct HeaderPeripherals {
    pub i2c: Peri<'static, hardware::TWISPI0>,
    pub i2c_data: Peri<'static, hardware::P0_31>,
    pub i2c_clock: Peri<'static, hardware::P0_02>,
    pub spi: Peri<'static, hardware::SPI2>,
    pub spi_clock: Peri<'static, hardware::P0_13>,
    pub spi_data_out: Peri<'static, hardware::P1_01>,
    pub spi_data_in: Peri<'static, hardware::P1_08>,
    pub spi_select: Peri<'static, hardware::P1_02>,
    pub uart: Peri<'static, hardware::UARTE1>,
    pub uart_receive: Peri<'static, hardware::P1_10>,
    pub uart_transmit: Peri<'static, hardware::P1_03>,
    pub uart_timer: Peri<'static, hardware::TIMER2>,
    pub uart_connection_start: Peri<'static, hardware::PPI_CH0>,
    pub uart_connection_count: Peri<'static, hardware::PPI_CH1>,
    pub uart_connection_group: Peri<'static, hardware::PPI_GROUP0>,
    pub adc: Peri<'static, hardware::SAADC>,
    pub adc_input: Peri<'static, hardware::P0_04>,
    pub pwm: Peri<'static, hardware::PWM0>,
    pub pwm_output: Peri<'static, hardware::P1_13>,
}

impl HeaderPeripherals {
    pub async fn mount(
        self,
        file_system: &VirtualFileSystem,
        task: task::TaskIdentifier,
    ) -> io_error::Result<()> {
        // TWIM0 and SPIM0 share a hardware instance. SPIM2 is independent.
        let i2c = twim::Twim::new(
            self.i2c,
            Interrupts,
            self.i2c_data,
            self.i2c_clock,
            twim::Config::default(),
            Box::leak(Box::new([0; I2C_COPY_LENGTH])),
        );
        drivers_peripherals::i2c::mount_i2c_device(
            file_system,
            task,
            "i2c0",
            NordicI2c::new(i2c),
            BusConfig::new(100_000),
        )
        .await?;

        let select = Output::new(self.spi_select, Level::High, OutputDrive::Standard);
        let spi = spim::Spim::new(
            self.spi,
            Interrupts,
            self.spi_clock,
            self.spi_data_in,
            self.spi_data_out,
            spim::Config::default(),
        );
        let spi = Box::leak(Box::new(NordicSpi::new(spi, [select])));
        drivers_peripherals::spi::mount_spi_device(
            file_system,
            task,
            2,
            0,
            spi,
            DeviceConfig::default(),
        )
        .await?;

        // The USB controller serves the console and logger. UARTE1 serves the header.
        let uart = buffered_uarte::BufferedUarte::new(
            self.uart,
            self.uart_timer,
            self.uart_connection_start,
            self.uart_connection_count,
            self.uart_connection_group,
            self.uart_receive,
            self.uart_transmit,
            Interrupts,
            uarte::Config::default(),
            Box::leak(Box::new([0; UART_RECEIVE_LENGTH])),
            Box::leak(Box::new([0; UART_TRANSMIT_LENGTH])),
        );
        drivers_peripherals::uart::mount_uart(
            file_system,
            task,
            "uart1",
            NordicUart::new(uart, UART_RECEIVE_LENGTH, &UART_WAKERS),
        )
        .await?;

        let adc = NordicAdc::new(self.adc, Interrupts, self.adc_input).await;
        drivers_peripherals::adc::mount_adc(file_system, task, "a0", adc).await?;

        let pwm = NordicPwm::new(self.pwm, self.pwm_output, 1000)
            .map_err(|_| io_error::Kind::InvalidArgument)?;
        let pwm = Box::leak(Box::new(pwm));
        drivers_peripherals::pwm::mount_pwm(file_system, task, "d5", pwm, ChannelId::new(0)).await
    }
}

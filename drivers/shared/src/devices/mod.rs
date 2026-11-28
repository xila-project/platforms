#[cfg(feature = "display-mipidsi")]
pub mod display;
mod hash;
#[cfg(feature = "network")]
mod http_client;
#[cfg(feature = "network")]
mod http_common;
#[cfg(feature = "http-request")]
pub mod http_request;
#[cfg(feature = "network")]
mod https_client;
#[cfg(feature = "input-queue")]
mod input_event_queue;
mod pointer_queue;
#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_arch = "wasm32"
))]
mod random;
mod sector_block_device;
pub mod terminal;
#[cfg(feature = "touch-ft6336")]
pub mod touch;
mod unsynchronized_time;

pub use hash::*;
#[cfg(feature = "network")]
pub use http_client::*;
#[cfg(feature = "network")]
pub use https_client::*;
#[cfg(feature = "input-queue")]
pub use input_event_queue::*;
pub use pointer_queue::*;
#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_arch = "wasm32"
))]
pub use random::*;
pub use sector_block_device::*;
pub use terminal::*;
pub use unsynchronized_time::*;

#[cfg(feature = "network")]
mod http_exchange;

#[cfg(feature = "neural-network-core")]
pub mod neural_network;

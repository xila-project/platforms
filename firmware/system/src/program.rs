//! The programs that are part of a product.

use alloc::boxed::Box;

use xila::{
    executable::{ExecutableContext, ExecutableTrait, ExecutableWrapper},
    file_system::CharacterDevice,
    io_error::Result,
    task::TaskIdentifier,
};

use crate::BoxedFuture;

type Context = &'static ExecutableContext;
type Mount = dyn FnOnce(Context, TaskIdentifier, &'static str) -> BoxedFuture<'static, Result<()>>;

pub(crate) enum Source {
    Device(Box<dyn FnOnce(Context) -> &'static dyn CharacterDevice>),
    Mounted(Box<Mount>),
}

/// An executable file whose code is in the image of the product.
pub struct Program {
    pub(crate) path: &'static str,
    pub(crate) source: Source,
}

impl Program {
    pub fn new(path: &'static str, executable: impl ExecutableTrait + 'static) -> Self {
        Self {
            path,
            source: Source::Device(Box::new(|context| {
                ExecutableWrapper::new(executable, context).leak()
            })),
        }
    }

    /// A program that is a device already, such as the WebAssembly runtime.
    pub fn device(path: &'static str, device: &'static dyn CharacterDevice) -> Self {
        Self {
            path,
            source: Source::Device(Box::new(move |_| device)),
        }
    }

    /// A program that mounts itself, because it decides who can start it.
    pub fn mounted(
        path: &'static str,
        mount: impl FnOnce(Context, TaskIdentifier, &'static str) -> BoxedFuture<'static, Result<()>>
        + 'static,
    ) -> Self {
        Self {
            path,
            source: Source::Mounted(Box::new(mount)),
        }
    }
}

//! Test only (`test-code-store`): install a program in the code store, interrupt
//! the installation with a reset, and run the program from the flash.
//!
//! `tools/dev/renode_smoke.py --code-store` reads the messages.

extern crate alloc;

use alloc::{boxed::Box, vec};
use core::{future::poll_fn, ptr, slice, task::Poll, time::Duration};

use sha2::{Digest as _, Sha256};
use stackful::Stack;
use xila::{
    code_store::{self, Digest, Store},
    file_system::{AccessFlags, CreateFlags, Flags},
    log,
    native_loader::{Error, Startup, StoredImage},
    task,
    virtual_file_system::{File, VirtualFileSystem},
};

/// The fixture of Core, linked at `EXTENT` (`tools/dev/build_stored_program.sh`).
const PROGRAM: &[u8] = include_bytes!(env!("XILA_STORED_PROGRAM"));
/// The first image of an empty store: after the two blocks of the journal.
const EXTENT: usize = 0x90f0_2000;
const STACK_SIZE: usize = 4096;

/// The bytes of the first image, in the window of the store.
///
/// # Safety
///
/// Nothing may change these bytes during the life of the slice.
unsafe fn installed() -> &'static [u8] {
    // SAFETY: the window covers these bytes for the rest of the program. The caller
    // excludes a change.
    unsafe { slice::from_raw_parts(ptr::with_exposed_provenance(EXTENT), PROGRAM.len()) }
}

/// Installs the program. The first installation stops in the middle.
async fn install(store: &Store<'_>, digest: Digest) {
    let (first, second) = PROGRAM.split_at(PROGRAM.len() / 2 / 16 * 16);
    // SAFETY: the slice ends here, before the reservation erases the bytes.
    let interrupted = unsafe { installed() }.starts_with(first);
    let mut writer = store.reserve(PROGRAM.len() as u32).expect("No free extent");
    writer.write(first).expect("Cannot write the first half");
    if !interrupted {
        log::information!("Code store test: reset during the installation");
        // Let the console send the message.
        task::Manager::sleep(Duration::from_millis(200)).await;
        cortex_m::peripheral::SCB::sys_reset();
    }
    writer.write(second).expect("Cannot write the second half");
    let generation = writer
        .verify(digest)
        .expect("Cannot verify the image")
        .activate()
        .expect("Cannot activate the image");
    log::information!("Code store test: installed generation {generation}");
}

/// Uses the flash for the store and for the root file system, with the program in
/// the flash as the source.
async fn use_flash(
    store: &Store<'_>,
    digest: Digest,
    installed: &[u8],
    virtual_file_system: &'static VirtualFileSystem,
    task: task::TaskIdentifier,
) {
    let mut writer = store.reserve(PROGRAM.len() as u32).expect("No free extent");
    writer.write(installed).expect("Cannot copy the image");
    // The drop of the result discards the copy.
    writer.verify(digest).expect("The copy is different");

    let mut file = File::open(
        virtual_file_system,
        task,
        &"/temporary/code_store",
        Flags::new(AccessFlags::Write, Some(CreateFlags::CREATE_TRUNCATE), None),
    )
    .await
    .expect("Cannot create the file");
    file.write(installed).await.expect("Cannot write the file");
    file.close(virtual_file_system)
        .await
        .expect("Cannot close the file");
}

pub async fn run(
    store: &'static Store<'static>,
    virtual_file_system: &'static VirtualFileSystem,
    task: task::TaskIdentifier,
    heap_used: impl Fn() -> usize,
) {
    let digest = Digest::decode(1, &Sha256::digest(PROGRAM)).expect("Invalid digest");
    let image = match StoredImage::open(store, 1, digest) {
        Err(Error::Store(code_store::Error::Missing)) => {
            install(store, digest).await;
            StoredImage::open(store, 1, digest)
        }
        found => {
            log::information!("Code store test: found generation 1");
            found
        }
    }
    .expect("Cannot open the image");

    let before = heap_used();
    let startup = Startup {
        arguments: vec!["a".into()],
        ..Startup::default()
    };
    // SAFETY: the image is the fixture of Core, which obeys the startup rules. One
    // executor polls it.
    let program = unsafe { image.start(Stack::new(STACK_SIZE), startup) };
    let mut program = Box::pin(program.expect("Cannot start the program"));
    // The program stops one time, with its state in RAM.
    let first = poll_fn(|context| Poll::Ready(program.as_mut().poll(context))).await;
    assert!(first.is_pending());
    let heap = heap_used() - before;
    // SAFETY: generation 1 is active and nothing retires it, so its bytes stay.
    let installed = unsafe { installed() };
    use_flash(store, digest, installed, virtual_file_system, task).await;
    let status = program.await;
    log::information!(
        "Code store test: {} bytes in flash, {heap} bytes of heap, status {status}",
        PROGRAM.len()
    );
}

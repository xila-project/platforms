#![cfg(target_os = "linux")]
//! The root file system mount of the firmware, on a NOR flash in memory.
extern crate critical_section;
testing_support::instantiate_global_allocator!();

use core::task::{Context, Poll};
use std::sync::Mutex;

use drivers_shared::root_file_system::{advice, free_application_entry, mount_or_format_blank};
use file_system::{
    AccessFlags, Attributes, BaseOperations, ControlCommand, ControlCommandIdentifier, CreateFlags,
    DirectBaseOperations, DirectBlockDevice, FileSystemOperations, Flags, MountOperations, Path,
    Size, SynchronousOperations,
    block_device::{ERASE, GET_BLOCK_COUNT, GET_BLOCK_SIZE},
};
use io_error::{Kind, Result};
use little_fs::{FileSystem, Options};
use shared::AnyByLayout;
use virtual_file_system::File;

const BLOCK_SIZE: usize = 4096;
const BLOCK_COUNT: usize = 64;
const OPTIONS: Options = Options::new(256).set_block_cycles(500);

/// The first two blocks of an empty volume that Core d9221331 formatted with
/// [`OPTIONS`]. The other bytes of the volume are erased. The last byte of the
/// root record is 0: this format has no version (core#1541).
const EARLIER_VOLUME: [&[u8]; 2] = [
    b"\x01\0\0\0\xF0\x0F\xFF\xF7littlefs\
      /\xE0\0\x10\x01\0\x02\0\0\x10\0\0@\0\0\0\
      \xFF\0\0\0\xFF\xFF\xFF\x7F\xFE\x03\0\0\x7F\xEF\xFC\x10\
      \x10\0\0\0\xE59L\xC0\x0F\xF0\0\x0Cg\xFE\x93\xC8",
    b"\x02\0\0\0\xF0\x0F\xFF\xF7littlefs\
      /\xE0\0\x10\x01\0\x02\0\0\x10\0\0@\0\0\0\
      \xFF\0\0\0\xFF\xFF\xFF\x7F\xFE\x03\0\0\x7F\xEF\xFC\x10\
      \x10\0\0\0\xE59L\xC0\x0F\xF0\0\x0C\xB7k\x96L\
      `\x1F\xFC4\0\0\0\0\0\0\0\0\0\0\0\0\
      \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\
      \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\
      \0\0\x02\0o\xEF\xFC8\x10\0\0\0\xE59L\xC0\
      \x0F\xF0\0\x04\x0C{\x1F\xE3",
];

/// NOR flash: an erase sets all bits of a block, a write only clears bits.
struct Flash(Mutex<State>);

struct State {
    data: Vec<u8>,
    block_count: usize,
    reads: usize,
    /// The number of the only read that fails, a transient error.
    failing_read: Option<usize>,
    writes: usize,
    erases: usize,
    /// The number of erases of each block of the superblock pair.
    superblock_erases: [usize; 2],
}

impl Flash {
    /// An erased flash.
    fn erased() -> &'static Self {
        Self::holding(vec![0xFF; BLOCK_COUNT * BLOCK_SIZE])
    }

    fn holding(data: Vec<u8>) -> &'static Self {
        Box::leak(Box::new(Self(Mutex::new(State {
            data,
            block_count: BLOCK_COUNT,
            reads: 0,
            failing_read: None,
            writes: 0,
            erases: 0,
            superblock_erases: [0; 2],
        }))))
    }

    /// A flash with a LittleFS file system, as an earlier boot leaves it.
    fn formatted() -> &'static Self {
        let flash = Self::erased();
        drop(FileSystem::new_format(flash, OPTIONS).unwrap());
        flash
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Mounts as the firmware does, and expects `error` and an unchanged flash.
    fn assert_kept(&'static self, error: Kind) {
        let (data, writes, erases) = {
            let state = self.state();
            (state.data.clone(), state.writes, state.erases)
        };
        assert_eq!(mount_or_format_blank(self, OPTIONS).map(drop), Err(error));
        let state = self.state();
        assert_eq!((state.writes, state.erases), (writes, erases));
        assert!(state.data == data);
    }

    /// Mounts as the firmware does, and returns whether it formatted the flash.
    fn mount(&'static self) -> bool {
        mount_or_format_blank(self, OPTIONS).unwrap().1
    }
}

impl DirectBaseOperations for Flash {
    fn read(&self, _: &mut Context<'_>, buffer: &mut [u8], position: Size) -> Poll<Result<usize>> {
        let mut state = self.state();
        let read = state.reads;
        state.reads += 1;
        if state.failing_read == Some(read) {
            return Poll::Ready(Err(Kind::InputOutput));
        }
        let position = position as usize;
        buffer.copy_from_slice(&state.data[position..position + buffer.len()]);
        Poll::Ready(Ok(buffer.len()))
    }

    fn write(&self, _: &mut Context<'_>, buffer: &[u8], position: Size) -> Poll<Result<usize>> {
        let mut state = self.state();
        state.writes += 1;
        let position = position as usize;
        for (stored, new) in state.data[position..].iter_mut().zip(buffer) {
            *stored &= new;
        }
        Poll::Ready(Ok(buffer.len()))
    }

    fn control(
        &self,
        _: &mut Context<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        file_system::ready(|| {
            let mut state = self.state();
            match command {
                GET_BLOCK_SIZE::IDENTIFIER => {
                    *GET_BLOCK_SIZE::cast_output(output)? = BLOCK_SIZE as u32;
                }
                GET_BLOCK_COUNT::IDENTIFIER => {
                    *GET_BLOCK_COUNT::cast_output(output)? = state.block_count as Size;
                }
                ERASE::IDENTIFIER => {
                    let range = ERASE::cast_input(input)?;
                    let start = range.position as usize;
                    state.data[start..start + range.size as usize].fill(0xFF);
                    state.erases += 1;
                    if let Some(erases) = state.superblock_erases.get_mut(start / BLOCK_SIZE) {
                        *erases += 1;
                    }
                }
                _ => return Err(Kind::Unsupported),
            }
            Ok(())
        })
    }
}

impl MountOperations for Flash {}
impl DirectBlockDevice for Flash {}

/// Changes a byte of the superblock entry in `block`, and keeps the magic.
fn corrupt_superblock(flash: &Flash, block: usize) {
    let start = block * BLOCK_SIZE;
    let data = &mut flash.state().data;
    assert_eq!(&data[start + 8..start + 16], b"littlefs");
    data[start + 20] ^= 0xFF;
    // Destroy each later commit of the block.
    data[start + 24..start + BLOCK_SIZE].fill(0);
}

#[test]
fn erased_flash_is_formatted_once() {
    let flash = Flash::erased();
    assert!(flash.mount());
    assert!(!flash.mount());
}

#[test]
fn data_without_a_littlefs_superblock_is_formatted() {
    // Zeros, and what an earlier partition layout can leave at this address.
    for byte in [0x00, 0x5A] {
        let flash = Flash::holding(vec![byte; BLOCK_COUNT * BLOCK_SIZE]);
        assert!(flash.mount());
        assert!(!flash.mount());
    }
}

#[test]
fn a_volume_with_another_block_count_is_kept() {
    let flash = Flash::formatted();
    for block_count in [BLOCK_COUNT / 2, BLOCK_COUNT * 2] {
        flash.state().block_count = block_count;
        flash.assert_kept(Kind::InvalidArgument);
    }
    flash.state().block_count = BLOCK_COUNT;
    assert!(!flash.mount());
}

#[test]
fn a_corrupted_superblock_is_kept() {
    let flash = Flash::formatted();
    corrupt_superblock(flash, 0);
    corrupt_superblock(flash, 1);
    flash.assert_kept(Kind::CorruptData);
}

#[test]
fn a_volume_with_the_earlier_record_format_is_kept() {
    let mut data = vec![0xFF; BLOCK_COUNT * BLOCK_SIZE];
    for (block, bytes) in data.chunks_mut(BLOCK_SIZE).zip(EARLIER_VOLUME) {
        block[..bytes.len()].copy_from_slice(bytes);
    }
    let flash = Flash::holding(data);
    // LittleFS itself mounts it.
    assert!(FileSystem::new(flash, OPTIONS).is_ok());
    flash.assert_kept(Kind::CorruptData);
}

#[test]
fn only_an_error_of_the_stored_data_mentions_an_erase() {
    for (error, erase) in [
        (Kind::CorruptData, true),
        (Kind::InvalidArgument, true),
        (Kind::InputOutput, false),
        (Kind::OutOfMemory, false),
    ] {
        assert_eq!(advice(error).contains("do not erase"), !erase);
        assert_eq!(advice(error).contains("deletes all its data"), erase);
        assert_eq!(
            advice(error).contains("the firmware that wrote it, as an update"),
            erase
        );
    }
}

#[test]
fn each_superblock_block_keeps_the_volume() {
    for (erased, corrupted) in [(0, 1), (1, 0)] {
        let flash = Flash::formatted();
        flash.state().data[erased * BLOCK_SIZE..(erased + 1) * BLOCK_SIZE].fill(0xFF);
        corrupt_superblock(flash, corrupted);
        flash.assert_kept(Kind::CorruptData);
    }
}

#[test]
fn a_transient_read_error_never_formats() {
    let flash = Flash::formatted();
    let first = flash.state().reads;
    assert!(!flash.mount());
    let reads = flash.state().reads - first;
    assert!(reads > 0);

    // Fail each read of a mount in turn.
    for read in 0..reads {
        let erases = flash.state().erases;
        let first = flash.state().reads;
        flash.state().failing_read = Some(first + read);
        match mount_or_format_blank(flash, OPTIONS) {
            Ok((_, formatted)) => assert!(!formatted),
            Err(error) => assert_eq!(error, Kind::InputOutput, "read {read}"),
        }
        assert_eq!(flash.state().erases, erases);
    }
    flash.state().failing_read = None;
    assert!(!flash.mount());
}

#[test]
fn the_first_read_error_leaves_the_flash_unchanged() {
    let flash = Flash::formatted();
    let first = flash.state().reads;
    flash.state().failing_read = Some(first);
    flash.assert_kept(Kind::InputOutput);
    assert!(!flash.mount());
}

#[test]
fn blank_flash_that_cannot_be_read_is_not_formatted() {
    // Count the reads of a mount that fails on erased flash. The last two read
    // the magic of the superblock pair.
    let flash = Flash::erased();
    assert!(FileSystem::new(flash, OPTIONS).is_err());
    let mount_reads = flash.state().reads;

    for read in 0..mount_reads + 2 {
        let flash = Flash::erased();
        flash.state().failing_read = Some(read);
        flash.assert_kept(Kind::InputOutput);
    }
}

/// Whether `block` holds the magic of a superblock entry.
fn holds_magic(flash: &Flash, block: usize) -> bool {
    flash.state().data[block * BLOCK_SIZE + 8..block * BLOCK_SIZE + 16] == *b"littlefs"
}

/// Writes files until LittleFS compacts each block of the superblock pair more
/// than once, and moves the root directory out of the pair.
fn use_until_the_superblock_expands(flash: &'static Flash) {
    // With few block cycles, LittleFS compacts the pair some times and then
    // expands the superblock. The value is not part of the format.
    let file_system = FileSystem::new(flash, OPTIONS.set_block_cycles(8)).unwrap();
    let path = Path::from_str("/file");
    let superblock_blocks = || {
        (0..BLOCK_COUNT)
            .filter(|&block| holds_magic(flash, block))
            .collect::<Vec<_>>()
    };
    let expanded = || {
        let erases = flash.state().superblock_erases;
        erases.iter().all(|&erases| erases > 2) && superblock_blocks().iter().any(|&b| b > 1)
    };

    for write in 0..1000_u32 {
        if expanded() {
            return;
        }
        if write != 0 {
            file_system.remove(path).unwrap();
        }
        file_system.create_file(path, &Attributes::new()).unwrap();
        let mut context = file_system::Context::new_empty();
        file_system
            .lookup_file(&mut context, path, Flags::from(AccessFlags::Write))
            .unwrap();
        file_system
            .write_sync(&mut context, &write.to_le_bytes(), 0)
            .unwrap();
        file_system.close(&mut context).unwrap();
    }
    let erases = flash.state().superblock_erases;
    panic!(
        "the superblock did not expand: {erases:?} {:?}",
        superblock_blocks()
    );
}

#[test]
fn a_used_volume_with_an_expanded_superblock_is_kept() {
    let used = || {
        let flash = Flash::formatted();
        use_until_the_superblock_expands(flash);
        assert!(holds_magic(flash, 0) && holds_magic(flash, 1));
        flash
    };

    let flash = used();
    assert!(!flash.mount());

    // The superblock pair is intact, and the rest of the volume is lost.
    flash.state().data[2 * BLOCK_SIZE..].fill(0);
    flash.assert_kept(Kind::CorruptData);

    // One block of the superblock pair is lost.
    for (erased, corrupted) in [(0, 1), (1, 0)] {
        let flash = used();
        flash.state().data[erased * BLOCK_SIZE..(erased + 1) * BLOCK_SIZE].fill(0xFF);
        corrupt_superblock(flash, corrupted);
        flash.assert_kept(Kind::CorruptData);
    }
}

#[task::test]
async fn only_an_entry_that_holds_no_data_is_freed() {
    let tasks = Box::leak(Box::new(task::Manager::new()));
    let users = Box::leak(Box::new(users::Manager::new()));
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let task = tasks.get_current_task_identifier().await;
    let file_system = FileSystem::new_format(Flash::erased(), OPTIONS).unwrap();
    // What a power loss leaves, and entries that can be data of the user.
    for (path, content) in [
        ("/interrupted", Some(&b""[..])),
        ("/data", Some(&b"data"[..])),
        ("/directory", None),
    ] {
        file_system
            .create_entry_without_attributes(Path::from_str(path), content)
            .unwrap();
    }
    let virtual_file_system =
        &virtual_file_system::initialize(tasks, users, time, file_system).unwrap();
    File::open(
        virtual_file_system,
        task,
        "/empty",
        Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None),
    )
    .await
    .unwrap()
    .close(virtual_file_system)
    .await
    .unwrap();

    for (path, free) in [
        ("/absent", true),
        ("/interrupted", true),
        ("/data", false),
        ("/directory", false),
        ("/empty", false),
    ] {
        assert_eq!(
            free_application_entry(virtual_file_system, task, path).await,
            free,
            "{path}"
        );
    }
}

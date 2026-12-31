//! The record of the radio start on a LittleFS volume in memory. Each boot of a
//! test mounts the volume again.

extern crate alloc;

#[path = "../src/wifi/startup.rs"]
mod startup;

use std::{
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    task::{Context, Poll},
};

use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectBlockDevice,
    MemoryDevice, MountOperations, Size, block_device::ERASE,
};
use io_error::{Kind, Result};
use shared::AnyByLayout;
use startup::{Boot, State, at_boot, record};
use task::TaskIdentifier;
use virtual_file_system::{AccessTimePolicy, File, MountOptions, VirtualFileSystem, hierarchy};

testing_support::instantiate_global_allocator!();

const BLOCK_SIZE: u32 = 4096;
const RECORD: &str = "/data/system/wifi_start";
const PROFILE: &str = "/configuration/system/wifi.json";

/// The storage of a board. It counts the accesses.
struct Storage {
    memory: MemoryDevice<BLOCK_SIZE>,
    reads: AtomicUsize,
    writes: AtomicUsize,
    /// The writes to blocks 0 and 1, the metadata of the root directory.
    root_writes: AtomicUsize,
    erases: AtomicUsize,
}

impl DirectBaseOperations for Storage {
    fn read(&self, context: &mut Context<'_>, buffer: &mut [u8], at: Size) -> Poll<Result<usize>> {
        self.reads.fetch_add(1, Relaxed);
        self.memory.read(context, buffer, at)
    }

    fn write(&self, context: &mut Context<'_>, buffer: &[u8], at: Size) -> Poll<Result<usize>> {
        self.writes.fetch_add(1, Relaxed);
        if at < 2 * Size::from(BLOCK_SIZE) {
            self.root_writes.fetch_add(1, Relaxed);
        }
        self.memory.write(context, buffer, at)
    }

    fn control(
        &self,
        context: &mut Context<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        if command != ERASE::IDENTIFIER {
            return self.memory.control(context, command, input, output);
        }
        let range = ERASE::cast_input(input)?;
        self.erases.fetch_add(1, Relaxed);
        self.memory
            .write(context, &vec![0xFF; range.size as usize], range.position)
            .map_ok(drop)
    }
}

impl MountOperations for Storage {}
impl DirectBlockDevice for Storage {}

impl Storage {
    fn new() -> &'static Self {
        let storage = Box::leak(Box::new(Self {
            memory: MemoryDevice::new(256 * BLOCK_SIZE as usize),
            reads: AtomicUsize::new(0),
            writes: AtomicUsize::new(0),
            root_writes: AtomicUsize::new(0),
            erases: AtomicUsize::new(0),
        }));
        little_fs::FileSystem::format(storage, Self::options()).unwrap();
        storage
    }

    /// The options of the root file system of each board.
    fn options() -> little_fs::Options {
        little_fs::Options::new(256).set_block_cycles(500)
    }

    /// Mounts the volume as a boot does.
    async fn boot(&'static self) -> (&'static VirtualFileSystem, TaskIdentifier) {
        let tasks = task::test_manager();
        let users = Box::leak(Box::new(users::Manager::new()));
        let time = Box::leak(Box::new(
            time::Manager::new(&testing_support::TimeDevice).unwrap(),
        ));
        let task = tasks.get_current_task_identifier().await;
        let volume = little_fs::FileSystem::new(self, Self::options()).unwrap();
        // A board stores no access time.
        let options = MountOptions::new().with_access_time_policy(AccessTimePolicy::Never);
        let file_system = Box::leak(Box::new(
            virtual_file_system::initialize_with_options(tasks, users, time, volume, 1, options)
                .unwrap(),
        ));
        hierarchy::create_default_hierarchy(file_system, task)
            .await
            .unwrap();
        (file_system, task)
    }
}

#[task::test]
async fn an_interrupted_start_gets_one_retry_at_each_second_boot() {
    let storage = Storage::new();
    // Each boot stops between the record and the end of the radio start.
    for expected in [
        Boot::Start,
        Boot::Retry,
        Boot::StayOff,
        Boot::Retry,
        Boot::StayOff,
    ] {
        let (file_system, task) = storage.boot().await;
        let boot = at_boot(file_system, task).await;
        assert_eq!(boot, expected);
        let state = match boot {
            Boot::Start => State::Started,
            Boot::Retry => State::Retried,
            _ => continue,
        };
        record(file_system, task, state).await.unwrap();
    }
}

#[task::test]
async fn a_start_that_returns_gives_the_retry_back() {
    for interrupted in [State::Started, State::Retried] {
        let storage = Storage::new();
        let (file_system, task) = storage.boot().await;
        record(file_system, task, interrupted).await.unwrap();
        record(file_system, task, State::Returned).await.unwrap();

        let (file_system, task) = storage.boot().await;
        assert_eq!(at_boot(file_system, task).await, Boot::Start);
        record(file_system, task, State::Started).await.unwrap();

        let (file_system, task) = storage.boot().await;
        assert_eq!(at_boot(file_system, task).await, Boot::Retry);
    }
}

#[task::test]
async fn a_record_without_a_known_state_has_one_result() {
    let storage = Storage::new();
    let (file_system, task) = storage.boot().await;
    // An empty file: a power cut after its creation, before the first record.
    for (contents, expected) in [(&[][..], Boot::Start), (&[0xFF][..], Boot::Retry)] {
        File::write_to_path(file_system, task, RECORD, contents)
            .await
            .unwrap();
        assert_eq!(at_boot(file_system, task).await, expected);
    }
    file_system.remove(task, &RECORD).await.unwrap();
    file_system.create_directory(task, &RECORD).await.unwrap();
    assert_eq!(
        at_boot(file_system, task).await,
        Boot::Unreadable(Kind::IsADirectory)
    );
}

/// Each boot was slower than the one before, because the start made and removed
/// a directory (platforms#938).
#[task::test]
async fn radio_starts_do_not_make_the_next_boot_slower() {
    const BOOTS: usize = 100;

    let storage = Storage::new();
    let (file_system, task) = storage.boot().await;
    File::write_to_path(file_system, task, PROFILE, &[b'x'; 120])
        .await
        .unwrap();
    record(file_system, task, State::Returned).await.unwrap();
    // This mount compacts the logs of the new volume.
    storage.boot().await;

    let mut first_reads = None;
    for boot in 0..BOOTS {
        let (file_system, task) = storage.boot().await;
        if boot == 0 {
            for counter in [&storage.writes, &storage.root_writes, &storage.erases] {
                counter.store(0, Relaxed);
            }
        }
        // A file that the boot reads, at a path of the usual depth.
        storage.reads.store(0, Relaxed);
        File::read_from_path(file_system, task, PROFILE, &mut Vec::new())
            .await
            .unwrap();
        let reads = storage.reads.load(Relaxed);
        assert_eq!(*first_reads.get_or_insert(reads), reads, "boot {boot}");

        assert_eq!(at_boot(file_system, task).await, Boot::Start);
        record(file_system, task, State::Started).await.unwrap();
        record(file_system, task, State::Returned).await.unwrap();
    }
    assert_eq!(storage.root_writes.load(Relaxed), 0);
    // Each start makes two small writes. An erase comes only when the log of the
    // directory grew by more than 1,024 bytes: the next mount then compacts it.
    assert!(storage.writes.load(Relaxed) >= 2 * BOOTS);
    assert!(storage.erases.load(Relaxed) <= BOOTS / 5);
}

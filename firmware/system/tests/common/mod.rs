//! A small product on a LittleFS file system in memory.

use std::cell::RefCell;

use drivers_std::devices::TimeDevice;
use system::{Base, Clock, Console, Program, System};
use xila::{
    executable::{ExecutableTrait, MainFuture, Standard},
    file_system::{AccessFlags, CreateFlags, Flags, MemoryDevice, Permissions},
    little_fs, task,
    virtual_file_system::File,
};

pub const DASHBOARD: &str = "/system/executables/dashboard";
pub const SHELL: &str = "/system/executables/shell";

thread_local! {
    /// What happened, in order. A test runs all its tasks on its own thread.
    static EVENTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub fn event(text: impl Into<String>) {
    EVENTS.with_borrow_mut(|events| events.push(text.into()));
}

/// Waits for the signal that a shutdown sends.
pub async fn until_stopped(manager: &task::Manager, task: task::TaskIdentifier) {
    while manager.peek_signal(task).unwrap().is_none() {
        task::Manager::sleep(core::time::Duration::from_millis(1)).await;
    }
}

/// Records its name, its arguments and its user, then waits.
struct Recorder<const SHELL: bool>;

impl<const SHELL: bool> ExecutableTrait for Recorder<SHELL> {
    fn main(standard: Standard<'static>, arguments: Vec<String>) -> MainFuture {
        Box::pin(async move {
            let manager = standard.context.task_manager;
            let task = manager.get_current_task_identifier().await;
            let user = manager.get_user(task).unwrap().as_u16();
            let name = if SHELL { "shell" } else { "dashboard" };
            event(format!("{name} {arguments:?} as {user}"));
            until_stopped(manager, task).await;
            Ok(())
        })
    }
}

pub fn base() -> Base {
    let disk = MemoryDevice::<512>::new_static(512 * 1024);
    little_fs::FileSystem::format(disk, little_fs::Options::new(256)).unwrap();
    let null = &drivers_core::NullDevice;
    Base::new(
        system::Storage::Mounted(Box::new(|| {
            little_fs::FileSystem::new(disk, little_fs::Options::new(256)).unwrap()
        })),
        Clock::host(&TimeDevice),
        Console::new(null, null),
        &drivers_shared::devices::RandomDevice,
        1,
    )
}

pub fn product() -> System {
    System::new("test", base())
        .on_failure(|part, error| event(format!("{part}: {error}")))
        .programs([
            Program::new(DASHBOARD, Recorder::<false>),
            Program::new(SHELL, Recorder::<true>),
        ])
}

/// Starts `system` and gives the events after the sessions had time to start.
pub async fn events(system: System) -> Vec<String> {
    system.start(task::test_manager()).await;
    for _ in 0..50 {
        task::Manager::sleep(core::time::Duration::from_millis(2)).await;
    }
    take_events()
}

pub fn take_events() -> Vec<String> {
    EVENTS.take()
}

/// Writes a file of root that each user can read and start.
pub async fn write(start: system::Start, path: &str, content: &str) {
    let files = start.virtual_file_system;
    let flags = Flags::new(AccessFlags::Write, Some(CreateFlags::CREATE_TRUNCATE), None);
    let mut file = File::open(files, start.task, path, flags).await.unwrap();
    file.write(content.as_bytes()).await.unwrap();
    file.close(files).await.unwrap();
    let permissions = Permissions::from_octal(if path.ends_with("json") { 0o644 } else { 0o755 });
    files
        .set_permissions(start.task, path, permissions.unwrap())
        .await
        .unwrap();
}

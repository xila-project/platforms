//! Check that a storage image leaves enough space for its first use.
//!
//! The program mounts a raw image in memory and does what the firmware does:
//! the first start, the first account, and the first launch of each installed
//! WebAssembly application, with the code of Core. It then compares the free
//! blocks with [`MARGIN_BLOCKS`]. The image file does not change.
//!
//! ```text
//! first_start IMAGE
//! ```
use std::{env, error::Error, fs, process};
use task::{Manager, TaskIdentifier};
use xila::{
    authentication,
    file_system::{MemoryDevice, Path},
    little_fs, memory_file_system, task, time, users,
    virtual_file_system::{
        self, AccessTimePolicy, Directory, ItemStatic, MountOptions, VirtualFileSystem, hierarchy,
    },
};

tools_image::instantiate_global_allocator!();

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The erase size of the flash memory of each board with a raw image.
const BLOCK_SIZE: u32 = 4096;

/// The free blocks that must stay after the first launch of each application.
///
/// LittleFS writes a new copy before it releases the old one, and a directory
/// takes two blocks. The first save of a setting or of a document can thus take
/// four blocks: two for a new directory, one for the file and one for its
/// temporary copy. The margin is for two of them, one from the system and one
/// from an application.
const MARGIN_BLOCKS: u64 = 8;

const ACCOUNTS: &str = "/system/accounts/users";
const BUNDLES: &str = "/applications/bundles";

static TASK_MANAGER: Manager = Manager::new();

#[task::run(
    executor = drivers_std::executor::instantiate_static_executor!(),
    manager = &TASK_MANAGER
)]
async fn main(task_manager: &'static Manager) {
    if let Err(error) = run(task_manager).await {
        eprintln!("first_start: {error}");
        process::exit(1);
    }
    process::exit(0);
}

async fn run(task_manager: &'static Manager) -> Result<()> {
    let mut arguments = env::args_os().skip(1);
    let (Some(image), None) = (arguments.next(), arguments.next()) else {
        return Err("usage: first_start <raw-image>".into());
    };
    let image = fs::read(image)?;
    if image.is_empty() || !image.len().is_multiple_of(BLOCK_SIZE as usize) {
        return Err("the size of the image is not a multiple of 4096 bytes".into());
    }
    let task = task_manager.get_current_task_identifier().await;
    let users_manager = Box::leak(Box::new(users::Manager::new()));
    let file_system = mount(image, task_manager, users_manager, task)
        .await
        .map_err(|error| format!("the first start failed: {error}"))?;

    let context = authentication::Context {
        virtual_file_system: file_system,
        task_manager,
        users_manager,
        task,
    };
    authentication::load_all_users_and_groups(&context)
        .await
        .map_err(|error| format!("the first start failed: {error}"))?;
    let seeded = free_blocks(file_system, task).await?;
    // An image can have an account, for example the Clock device.
    let accounts = names(file_system, task, ACCOUNTS).await?;
    let user = match accounts.first() {
        Some(name) => name
            .strip_suffix(".json")
            .and_then(|identifier| identifier.parse().ok())
            .map(users::UserIdentifier::new)
            .filter(|user| users_manager.get_user_name(*user).is_ok())
            .ok_or_else(|| format!("the account record {name} is not valid"))?,
        None => authentication::user::create_first_user(&context, "administrator", "password")
            .await
            .map_err(|error| format!("the first account failed: {error}"))?,
    };
    file_system
        .ensure_user_home(task, user)
        .await
        .map_err(|error| format!("the home of the first account failed: {error}"))?;
    let before = free_blocks(file_system, task).await?;
    println!("Free blocks: {seeded} after the first start, {before} after the first account");

    let applications = names(file_system, task, BUNDLES).await?;
    for (count, application) in applications.iter().enumerate() {
        file_system
            .ensure_user_application_directories(task, user, application)
            .await
            .map_err(|error| {
                format!(
                    "the first launch of {application} failed after {count} of {} applications: \
                     {error}. The first account left {before} free blocks",
                    applications.len()
                )
            })?;
    }
    let after = free_blocks(file_system, task).await?;
    println!(
        "Free blocks: {after} after the first launch of {} applications (at least {MARGIN_BLOCKS} are necessary)",
        applications.len()
    );
    if after < MARGIN_BLOCKS {
        return Err(format!(
            "the image leaves {after} free blocks after the first launch of its applications, \
             and at least {MARGIN_BLOCKS} are necessary. Remove files or applications from it"
        )
        .into());
    }
    Ok(())
}

/// Mount the image and create the default directories, as the board firmware.
async fn mount(
    image: Vec<u8>,
    task_manager: &'static Manager,
    users_manager: &'static users::Manager,
    task: TaskIdentifier,
) -> std::result::Result<&'static VirtualFileSystem, xila::io_error::Kind> {
    let device = Box::leak(Box::new(MemoryDevice::<BLOCK_SIZE>::from_vec(image)));
    let root =
        little_fs::FileSystem::new(device, little_fs::Options::new(256).set_block_cycles(500))?;
    let time_manager = Box::leak(Box::new(
        time::Manager::new(&drivers_std::devices::TimeDevice).expect("the time manager"),
    ));
    let file_system: &'static VirtualFileSystem = Box::leak(Box::new(
        virtual_file_system::initialize_with_options(
            task_manager,
            users_manager,
            time_manager,
            root,
            1,
            MountOptions::new().with_access_time_policy(AccessTimePolicy::Never),
        )
        .expect("the virtual file system"),
    ));
    // These directories are in RAM on each board.
    file_system
        .mount_file_system(memory_file_system::FileSystem::new(), Path::DEVICES, task)
        .await?;
    hierarchy::create_default_hierarchy(file_system, task).await?;
    file_system
        .mount_file_system(
            memory_file_system::FileSystem::new(),
            Path::SYSTEM_EXECUTABLES,
            task,
        )
        .await?;
    hierarchy::clear_temporary(file_system, task).await?;
    // The salt of the password of the first account.
    file_system
        .mount_static(
            task,
            &"/devices/random/source",
            ItemStatic::CharacterDevice(&drivers_shared::devices::RandomDevice),
        )
        .await?;
    Ok(file_system)
}

async fn free_blocks(file_system: &VirtualFileSystem, task: TaskIdentifier) -> Result<u64> {
    file_system
        .get_volume_statistics(task, &"/")
        .await
        .map(|statistics| statistics.free_block_count)
        .map_err(|error| error.to_string().into())
}

/// The names of the entries of a directory, in order.
async fn names(
    file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    path: &str,
) -> Result<Vec<String>> {
    let failed = |error| format!("cannot read {path}: {error}");
    let mut directory = Directory::open(file_system, task, path)
        .await
        .map_err(failed)?;
    let mut names = Vec::new();
    while let Some(entry) = directory.read().await.map_err(failed)? {
        if !matches!(entry.name.as_str(), "." | "..") {
            names.push(entry.name);
        }
    }
    directory.close(file_system).await.map_err(failed)?;
    names.sort();
    Ok(names)
}

#![cfg(target_arch = "wasm32")]

use drivers_wasm::devices::DriveDevice;
use file_system::{
    DirectBaseOperations, DirectBlockDevice, DirectSynchronousOperations, MountOperations, Path,
    Position,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::*;
use web_sys::FileSystemDirectoryHandle;
use xila::io_error::Kind;

wasm_bindgen_test_configure!(run_in_browser);
drivers_wasm::memory::instantiate_global_allocator!();

#[path = "../../../examples/wasm/src/storage.rs"]
mod storage;

#[path = "opfs/bootstrap.rs"]
mod bootstrap;

fn name() -> String {
    format!("xila-opfs-test-{}.img", js_sys::Math::random())
}

async fn remove(name: &str) {
    let directory = JsFuture::from(
        web_sys::window()
            .unwrap()
            .navigator()
            .storage()
            .get_directory(),
    )
    .await
    .unwrap()
    .dyn_into::<FileSystemDirectoryHandle>()
    .unwrap();
    JsFuture::from(directory.remove_entry(name)).await.unwrap();
}

#[wasm_bindgen_test]
async fn saves_and_reopens_without_erasing_existing_data() {
    let name = name();
    let drive = DriveDevice::new(Path::from_str(&name), 4096).await.unwrap();
    assert_eq!(drive.get_block_size(), Ok(512));
    assert_eq!(drive.get_block_count(), Ok(8));
    assert_eq!(drive.write_sync(b"persistent", 513), Ok(10));
    drive.sync().await.unwrap();
    drop(drive);

    let drive = DriveDevice::new(Path::from_str(&name), 4096).await.unwrap();
    let mut buffer = [0; 10];
    assert_eq!(drive.read_sync(&mut buffer, 513), Ok(10));
    assert_eq!(&buffer, b"persistent");
    assert_eq!(drive.read_sync(&mut buffer, 0), Ok(10));
    assert_eq!(buffer, [0; 10]);
    drop(drive);
    remove(&name).await;
}

#[wasm_bindgen_test]
async fn bounds_and_seeking_are_checked() {
    let name = name();
    let drive = DriveDevice::new(Path::from_str(&name), 512).await.unwrap();
    assert_eq!(drive.write_sync(b"abcd", 510), Ok(2));
    let mut buffer = [0xff; 4];
    assert_eq!(drive.read_sync(&mut buffer, 510), Ok(2));
    assert_eq!(buffer, [b'a', b'b', 0xff, 0xff]);
    assert_eq!(drive.read_sync(&mut buffer, 512), Ok(0));
    assert_eq!(drive.write_sync(b"x", 512), Ok(0));
    assert_eq!(
        drive.read_sync(&mut buffer, u64::MAX),
        Err(Kind::InvalidArgument)
    );
    assert_eq!(drive.write_sync(b"x", 513), Err(Kind::InvalidArgument));
    assert_eq!(drive.set_position(10, &Position::Current(-5)), Ok(5));
    assert_eq!(drive.set_position(0, &Position::End(-1)), Ok(511));
    assert_eq!(
        drive.set_position(0, &Position::Start(513)),
        Err(Kind::InvalidArgument)
    );
    assert_eq!(
        drive.set_position(0, &Position::Current(-1)),
        Err(Kind::InvalidArgument)
    );
    drive.sync().await.unwrap();
    drop(drive);
    remove(&name).await;
}

#[wasm_bindgen_test]
async fn invalid_geometry_and_names_are_rejected() {
    for size in [0, 1, 513, usize::MAX] {
        assert!(matches!(
            DriveDevice::new(Path::new("invalid.img"), size).await,
            Err(Kind::InvalidArgument)
        ));
    }
    for name in ["", ".", "..", "nested/disk.img"] {
        assert!(matches!(
            DriveDevice::new(Path::from_str(name), 512).await,
            Err(Kind::InvalidPath)
        ));
    }
}

#[wasm_bindgen_test]
async fn opening_with_a_different_size_does_not_truncate_the_disk() {
    let name = name();
    let drive = DriveDevice::new(Path::from_str(&name), 512).await.unwrap();
    drive.write_sync(b"keep", 0).unwrap();
    drive.sync().await.unwrap();
    drop(drive);
    assert!(matches!(
        DriveDevice::new(Path::from_str(&name), 1024).await,
        Err(Kind::InvalidArgument)
    ));
    let drive = DriveDevice::new(Path::from_str(&name), 512).await.unwrap();
    let mut buffer = [0; 4];
    drive.read_sync(&mut buffer, 0).unwrap();
    assert_eq!(&buffer, b"keep");
    drop(drive);
    remove(&name).await;
}

#[wasm_bindgen_test]
async fn simultaneous_writers_are_rejected_and_unmount_releases_the_lock() {
    let name = name();
    let drive = DriveDevice::new(Path::from_str(&name), 512).await.unwrap();
    assert!(matches!(
        DriveDevice::new(Path::from_str(&name), 512).await,
        Err(Kind::ResourceBusy)
    ));
    drive.write_sync(b"dirty", 0).unwrap();
    assert_eq!(drive.unmount(), Err(Kind::ResourceBusy));
    drive.sync().await.unwrap();
    drive.unmount().unwrap();
    assert_eq!(
        drive.read_sync(&mut [0; 1], 0),
        Err(Kind::DeviceUnavailable)
    );
    assert_eq!(drive.sync().await, Err(Kind::DeviceUnavailable));
    let other = DriveDevice::new(Path::from_str(&name), 512).await.unwrap();
    drop(other);
    remove(&name).await;
}

#[wasm_bindgen_test]
async fn stops_writes_before_sync_and_unmount() {
    let name = name();
    let drive = DriveDevice::new(Path::from_str(&name), 512).await.unwrap();
    drive.write_sync(b"saved", 0).unwrap();

    drive.stop_writes();

    assert_eq!(drive.write_sync(b"lost", 0), Err(Kind::ResourceBusy));
    drive.sync().await.unwrap();
    drive.unmount().unwrap();

    let reopened = DriveDevice::new(Path::from_str(&name), 512).await.unwrap();
    let mut contents = [0; 5];
    reopened.read_sync(&mut contents, 0).unwrap();
    assert_eq!(&contents, b"saved");
    reopened.unmount().unwrap();
    remove(&name).await;
}

#[wasm_bindgen_test]
async fn writes_during_a_save_are_saved_by_the_next_sync() {
    use std::{
        future::Future,
        task::{Context, Poll, Waker},
    };
    let name = name();
    let drive = DriveDevice::new(Path::from_str(&name), 512).await.unwrap();
    drive.write_sync(b"old", 0).unwrap();
    let started = pause_next_save();
    let mut save = std::pin::pin!(drive.sync());
    let mut context = Context::from_waker(Waker::noop());
    assert!(matches!(save.as_mut().poll(&mut context), Poll::Pending));
    let release = JsFuture::from(started)
        .await
        .unwrap()
        .dyn_into::<js_sys::Function>()
        .unwrap();
    drive.write_sync(b"new", 0).unwrap();
    release.call0(&JsValue::NULL).unwrap();
    save.await.unwrap();
    assert_eq!(drive.unmount(), Err(Kind::ResourceBusy));
    drive.sync().await.unwrap();
    drive.unmount().unwrap();
    let reopened = DriveDevice::new(Path::from_str(&name), 512).await.unwrap();
    let mut buffer = [0; 3];
    reopened.read_sync(&mut buffer, 0).unwrap();
    assert_eq!(&buffer, b"new");
    drop(reopened);
    remove(&name).await;
}

#[wasm_bindgen(inline_js = "
export function failNextSave() {
    const prototype = FileSystemFileHandle.prototype;
    const original = prototype.createWritable;
    prototype.createWritable = function(...args) {
        prototype.createWritable = original;
        return Promise.reject(new DOMException('Test quota exhaustion', 'QuotaExceededError'));
    };
}
export function hideCreateWritable() {
    const prototype = FileSystemFileHandle.prototype;
    const original = prototype.createWritable;
    prototype.createWritable = undefined;
    return () => { prototype.createWritable = original; };
}
export function recordWrites() {
    const prototype = FileSystemWritableFileStream.prototype;
    const original = prototype.write;
    const writes = [];
    prototype.write = function(chunk) {
        writes.push(chunk.position, chunk.data.byteLength);
        return original.call(this, chunk);
    };
    return () => { prototype.write = original; return new Float64Array(writes); };
}
export async function readFile(name) {
    const directory = await navigator.storage.getDirectory();
    const file = await (await directory.getFileHandle(name)).getFile();
    return new Uint8Array(await file.arrayBuffer());
}
export async function cutFile(name, size) {
    const directory = await navigator.storage.getDirectory();
    const handle = await directory.getFileHandle(name);
    const stream = await handle.createWritable({keepExistingData: true});
    await stream.truncate(size);
    await stream.close();
}
export function pauseNextSave() {
    return new Promise(started => {
        const prototype = FileSystemFileHandle.prototype;
        const original = prototype.createWritable;
        prototype.createWritable = async function(...args) {
            prototype.createWritable = original;
            const stream = await original.apply(this, args);
            await new Promise(release => started(release));
            return stream;
        };
    });
}
let failedStream;
export function failNextSaveStage(stage) {
    const prototype = FileSystemFileHandle.prototype;
    const original = prototype.createWritable;
    prototype.createWritable = async function(...args) {
        prototype.createWritable = original;
        failedStream = await original.apply(this, args);
        failedStream[stage] = () => Promise.reject(new DOMException('Test storage failure', 'QuotaExceededError'));
        return failedStream;
    };
}
export async function failedStreamAcceptsWrites() {
    try {
        await FileSystemWritableFileStream.prototype.write.call(failedStream, new Uint8Array([1]));
        return true;
    } catch (_) {
        return false;
    }
}
")]
extern "C" {
    #[wasm_bindgen(js_name = failNextSave)]
    fn fail_next_save();
    #[wasm_bindgen(js_name = hideCreateWritable)]
    fn hide_create_writable() -> js_sys::Function;
    #[wasm_bindgen(js_name = recordWrites)]
    fn record_writes() -> js_sys::Function;
    #[wasm_bindgen(js_name = readFile)]
    async fn read_file(name: &str) -> JsValue;
    #[wasm_bindgen(js_name = cutFile)]
    async fn cut_file(name: &str, size: u32);
    #[wasm_bindgen(js_name = pauseNextSave)]
    fn pause_next_save() -> js_sys::Promise;
    #[wasm_bindgen(js_name = failNextSaveStage)]
    fn fail_next_save_stage(stage: &str);
    #[wasm_bindgen(js_name = failedStreamAcceptsWrites)]
    fn failed_stream_accepts_writes() -> js_sys::Promise;
}

async fn failed_stream_save_preserves_disk_and_retries(stage: &str) {
    let name = name();
    let drive = DriveDevice::new(Path::from_str(&name), 512).await.unwrap();
    drive.write_sync(b"old", 0).unwrap();
    drive.sync().await.unwrap();
    drive.write_sync(b"new", 0).unwrap();
    fail_next_save_stage(stage);
    assert_eq!(drive.sync().await, Err(Kind::NoSpace));
    assert_eq!(drive.unmount(), Err(Kind::ResourceBusy));
    // Exercise the real stream after failure: an aborted stream rejects I/O.
    assert_eq!(
        JsFuture::from(failed_stream_accepts_writes())
            .await
            .unwrap(),
        JsValue::FALSE
    );
    let directory = JsFuture::from(
        web_sys::window()
            .unwrap()
            .navigator()
            .storage()
            .get_directory(),
    )
    .await
    .unwrap()
    .dyn_into::<FileSystemDirectoryHandle>()
    .unwrap();
    let handle = JsFuture::from(directory.get_file_handle(&name))
        .await
        .unwrap()
        .dyn_into::<web_sys::FileSystemFileHandle>()
        .unwrap();
    let file = JsFuture::from(handle.get_file())
        .await
        .unwrap()
        .dyn_into::<web_sys::File>()
        .unwrap();
    let contents = JsFuture::from(file.array_buffer()).await.unwrap();
    assert_eq!(
        js_sys::Uint8Array::new(&contents).subarray(0, 3).to_vec(),
        b"old"
    );
    drive.sync().await.unwrap();
    drop(drive);
    let drive = DriveDevice::new(Path::from_str(&name), 512).await.unwrap();
    let mut buffer = [0; 3];
    drive.read_sync(&mut buffer, 0).unwrap();
    assert_eq!(&buffer, b"new");
    drop(drive);
    remove(&name).await;
}

#[wasm_bindgen_test]
async fn a_save_writes_only_the_changed_blocks() {
    const BLOCK: usize = 64 * 1024;
    // The last block is not complete.
    const SIZE: usize = 40 * BLOCK + 512;
    let name = name();
    let drive = DriveDevice::new(Path::from_str(&name), SIZE).await.unwrap();
    let recorded = |stop: js_sys::Function| {
        stop.call0(&JsValue::NULL)
            .unwrap()
            .unchecked_into::<js_sys::Float64Array>()
            .to_vec()
    };

    // A new disk is complete in the first save.
    let stop = record_writes();
    drive.sync().await.unwrap();
    assert_eq!(recorded(stop), [0.0, SIZE as f64]);

    // Two adjacent blocks, one block after the first 32, and the last one.
    let writes = [BLOCK - 1, 33 * BLOCK + 7, SIZE - 2];
    for position in writes {
        drive.write_sync(b"ab", position as u64).unwrap();
    }
    let stop = record_writes();
    drive.sync().await.unwrap();
    drive.sync().await.unwrap();
    let block = BLOCK as f64;
    assert_eq!(
        recorded(stop),
        [0.0, 2.0 * block, 33.0 * block, block, 40.0 * block, 512.0]
    );

    // A failed save keeps its blocks, and the next save adds the later ones.
    drive.write_sync(b"cd", 5 * BLOCK as u64).unwrap();
    fail_next_save();
    assert_eq!(drive.sync().await, Err(Kind::NoSpace));
    drive.write_sync(b"cd", 9 * BLOCK as u64).unwrap();
    let stop = record_writes();
    drive.sync().await.unwrap();
    assert_eq!(recorded(stop), [5.0 * block, block, 9.0 * block, block]);
    drop(drive);

    let drive = DriveDevice::new(Path::from_str(&name), SIZE).await.unwrap();
    let mut expected = vec![0; SIZE];
    for position in writes {
        expected[position..position + 2].copy_from_slice(b"ab");
    }
    for position in [5 * BLOCK, 9 * BLOCK] {
        expected[position..position + 2].copy_from_slice(b"cd");
    }
    let mut saved = vec![1; SIZE];
    drive.read_sync(&mut saved, 0).unwrap();
    assert!(saved == expected, "the saved disk differs from the cache");
    drop(drive);
    remove(&name).await;
}

#[wasm_bindgen_test]
async fn a_save_restores_a_file_that_changed_outside_the_page() {
    const SIZE: usize = 4 * 64 * 1024;
    let name = name();
    let drive = DriveDevice::new(Path::from_str(&name), SIZE).await.unwrap();
    let mut expected = vec![7; SIZE];
    drive.write_sync(&expected, 0).unwrap();
    drive.sync().await.unwrap();

    for (position, removed) in [(0, true), (SIZE / 2, false)] {
        if removed {
            remove(&name).await;
        } else {
            cut_file(&name, 512).await;
        }
        drive.write_sync(b"new", position as u64).unwrap();
        expected[position..position + 3].copy_from_slice(b"new");
        drive.sync().await.unwrap();
        let saved = js_sys::Uint8Array::from(read_file(&name).await).to_vec();
        assert!(
            saved == expected,
            "removed: {removed}, the saved file differs from the cache"
        );
    }
    drop(drive);
    remove(&name).await;
}

#[wasm_bindgen_test]
async fn a_browser_without_create_writable_reports_a_failed_save() {
    let name = name();
    let drive = DriveDevice::new(Path::from_str(&name), 512).await.unwrap();
    drive.write_sync(b"new", 0).unwrap();
    let restore = hide_create_writable();
    let result = drive.sync().await;
    restore.call0(&JsValue::UNDEFINED).unwrap();
    assert_eq!(result, Err(Kind::InputOutput));
    // The data is still unsaved, and the next save works.
    assert_eq!(drive.unmount(), Err(Kind::ResourceBusy));
    drive.sync().await.unwrap();
    drop(drive);
    remove(&name).await;
}

#[wasm_bindgen_test]
async fn failed_write_aborts_the_stream_and_preserves_the_disk() {
    failed_stream_save_preserves_disk_and_retries("write").await;
}

#[wasm_bindgen_test]
async fn failed_commit_aborts_the_stream_and_preserves_the_disk() {
    failed_stream_save_preserves_disk_and_retries("close").await;
}

#[wasm_bindgen_test]
async fn failed_save_keeps_the_committed_disk_and_can_be_retried() {
    let name = name();
    let drive = DriveDevice::new(Path::from_str(&name), 512).await.unwrap();
    drive.write_sync(b"old", 0).unwrap();
    drive.sync().await.unwrap();
    drive.write_sync(b"new", 0).unwrap();
    fail_next_save();
    assert_eq!(drive.sync().await, Err(Kind::NoSpace));
    assert_eq!(drive.unmount(), Err(Kind::ResourceBusy));
    let directory = JsFuture::from(
        web_sys::window()
            .unwrap()
            .navigator()
            .storage()
            .get_directory(),
    )
    .await
    .unwrap()
    .dyn_into::<FileSystemDirectoryHandle>()
    .unwrap();
    let handle = JsFuture::from(directory.get_file_handle(&name))
        .await
        .unwrap()
        .dyn_into::<web_sys::FileSystemFileHandle>()
        .unwrap();
    let file = JsFuture::from(handle.get_file())
        .await
        .unwrap()
        .dyn_into::<web_sys::File>()
        .unwrap();
    let contents = JsFuture::from(file.array_buffer()).await.unwrap();
    assert_eq!(
        js_sys::Uint8Array::new(&contents).subarray(0, 3).to_vec(),
        b"old"
    );
    drive.sync().await.unwrap();
    drop(drive);
    let drive = DriveDevice::new(Path::from_str(&name), 512).await.unwrap();
    let mut buffer = [0; 3];
    drive.read_sync(&mut buffer, 0).unwrap();
    assert_eq!(&buffer, b"new");
    drop(drive);
    remove(&name).await;
}

#[wasm_bindgen_test]
async fn cancelled_save_waiters_do_not_allow_an_old_snapshot_to_overwrite_new_data() {
    use std::{
        future::Future,
        task::{Context, Waker},
    };
    let name = name();
    let drive = DriveDevice::new(Path::from_str(&name), 512).await.unwrap();
    drive.write_sync(b"old", 0).unwrap();
    let started = pause_next_save();
    let mut save = Box::pin(drive.sync());
    assert!(
        save.as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    let release = JsFuture::from(started)
        .await
        .unwrap()
        .dyn_into::<js_sys::Function>()
        .unwrap();
    assert_eq!(drive.unmount(), Err(Kind::ResourceBusy));
    drop(save);
    drive.write_sync(b"new", 0).unwrap();
    release.call0(&JsValue::NULL).unwrap();
    drive.sync().await.unwrap();
    drop(drive);
    let drive = DriveDevice::new(Path::from_str(&name), 512).await.unwrap();
    let mut buffer = [0; 3];
    drive.read_sync(&mut buffer, 0).unwrap();
    assert_eq!(&buffer, b"new");
    drop(drive);
    remove(&name).await;
}

#[wasm_bindgen_test]
async fn littlefs_file_and_mbr_survive_reopening_the_opfs_disk() {
    use file_system::{
        AccessFlags, Attributes, BaseOperations, Context, FileSystemOperations, Flags,
        SynchronousOperations,
        mbr::{Mbr, PartitionKind, XILA_DISK_SIGNATURE},
    };
    let name = name();
    // Match the example's static devices. Unmount releases the disk-sized
    // cache and browser lock; only the small wrappers live for the test process.
    let drive = Box::leak(Box::new(
        DriveDevice::new(Path::from_str(&name), 4 * 1024 * 1024)
            .await
            .unwrap(),
    ));
    let partition = Box::leak(Box::new(
        Mbr::find_or_create_partition_with_signature(
            drive,
            XILA_DISK_SIGNATURE,
            PartitionKind::Xila,
        )
        .unwrap(),
    ));
    let file_system =
        little_fs::FileSystem::get_or_format(partition, little_fs::Options::new(256)).unwrap();
    file_system
        .create_file(Path::new("/saved.txt"), &Attributes::new())
        .unwrap();
    let mut context = Context::new_empty();
    file_system
        .lookup_file(
            &mut context,
            Path::new("/saved.txt"),
            Flags::from(AccessFlags::Write),
        )
        .unwrap();
    file_system
        .write_sync(&mut context, b"saved across reload", 0)
        .unwrap();
    file_system.close(&mut context).unwrap();
    drop(file_system);
    drive.sync().await.unwrap();
    drive.unmount().unwrap();

    let drive = Box::leak(Box::new(
        DriveDevice::new(Path::from_str(&name), 4 * 1024 * 1024)
            .await
            .unwrap(),
    ));
    assert_eq!(
        Mbr::read_from_device(drive).unwrap().get_disk_signature(),
        XILA_DISK_SIGNATURE
    );
    let partition = Box::leak(Box::new(
        Mbr::find_or_create_partition_with_signature(
            drive,
            XILA_DISK_SIGNATURE,
            PartitionKind::Xila,
        )
        .unwrap(),
    ));
    // Mount without formatting: a broken persistence implementation must fail.
    let file_system = little_fs::FileSystem::new(partition, little_fs::Options::new(256)).unwrap();
    let mut context = Context::new_empty();
    file_system
        .lookup_file(
            &mut context,
            Path::new("/saved.txt"),
            Flags::from(AccessFlags::Read),
        )
        .unwrap();
    let mut buffer = [0; 19];
    assert_eq!(file_system.read_sync(&mut context, &mut buffer, 0), Ok(19));
    assert_eq!(&buffer, b"saved across reload");
    file_system.close(&mut context).unwrap();
    drop(file_system);
    drive.sync().await.unwrap();
    drive.unmount().unwrap();
    remove(&name).await;
}

#[wasm_bindgen_test]
async fn existing_disk_never_requires_a_seed_fetch() {
    let name = name();
    let drive = DriveDevice::new(Path::from_str(&name), 4096).await.unwrap();
    drive.write_sync(b"saved", 512).unwrap();
    drive.sync().await.unwrap();
    drop(drive);
    let drive = DriveDevice::new_seeded(
        Path::from_str(&name),
        4096,
        "invalid-protocol://must-not-fetch",
    )
    .await
    .unwrap();
    let mut bytes = [0; 5];
    drive.read_sync(&mut bytes, 512).unwrap();
    assert_eq!(&bytes, b"saved");
    drop(drive);
    remove(&name).await;
}

#[wasm_bindgen_test]
async fn failed_seed_download_keeps_an_empty_disk_retryable() {
    let name = name();
    assert!(
        DriveDevice::new_seeded(Path::from_str(&name), 4096, "invalid-protocol://offline")
            .await
            .is_err()
    );
    let drive = DriveDevice::new(Path::from_str(&name), 4096).await.unwrap();
    assert!(drive.is_new());
    drop(drive);
    remove(&name).await;
}

#[wasm_bindgen_test]
async fn rebuilding_replaces_the_saved_image_only_after_sync() {
    let name = name();
    let path = Path::from_str(&name);
    let original = DriveDevice::new(path, 1024).await.unwrap();
    original.write_sync(b"saved", 0).unwrap();
    original.sync().await.unwrap();
    original.unmount().unwrap();

    let seed = [42; 512];
    let array = js_sys::Uint8Array::from(seed.as_slice());
    let blob = web_sys::Blob::new_with_u8_array_sequence(&js_sys::Array::of1(&array)).unwrap();
    let url = web_sys::Url::create_object_url_with_blob(&blob).unwrap();

    let rebuilt = DriveDevice::new_memory_from_seed(seed.len(), &url)
        .await
        .unwrap()
        .into_persistent(path, true)
        .await
        .unwrap();
    assert!(rebuilt.is_new());
    rebuilt.discard_unsaved().unwrap();

    let original = DriveDevice::new(path, 1024).await.unwrap();
    let mut bytes = [0; 5];
    original.read_sync(&mut bytes, 0).unwrap();
    assert_eq!(&bytes, b"saved");
    original.unmount().unwrap();

    let rebuilt = DriveDevice::new_memory_from_seed(seed.len(), &url)
        .await
        .unwrap()
        .into_persistent(path, true)
        .await
        .unwrap();
    rebuilt.sync().await.unwrap();
    rebuilt.unmount().unwrap();
    web_sys::Url::revoke_object_url(&url).unwrap();

    let reopened = DriveDevice::new(path, seed.len()).await.unwrap();
    let mut bytes = [0; 512];
    reopened.read_sync(&mut bytes, 0).unwrap();
    assert_eq!(bytes, seed);
    reopened.unmount().unwrap();
    remove(&name).await;
}

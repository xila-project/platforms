//! Main-thread browser disk with optional origin-private file storage.
//!
//! All reads and writes use a disk-sized memory cache. Persistent disks hold
//! a Web Lock and save through [`DriveDevice::sync`]. A save writes only the
//! blocks that changed, and the browser replaces the file atomically. At most
//! one save runs, with a copy of these blocks. Memory disks have no browser
//! storage.

#[cfg(target_feature = "atomics")]
compile_error!("The browser drive requires a single browser thread");

use alloc::{string::String, sync::Arc, vec, vec::Vec};
use core::sync::atomic::{AtomicBool, Ordering};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex, signal::Signal};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectBlockDevice,
    MountOperations, Path, Position, Size,
    block_device::{GET_BLOCK_COUNT, GET_BLOCK_SIZE},
    mount::MutexMountWrapper,
};
use io_error::Kind;
use js_sys::Uint8Array;
use shared::AnyByLayout;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    DomException, File, FileSystemCreateWritableOptions, FileSystemDirectoryHandle,
    FileSystemFileHandle, FileSystemGetFileOptions, FileSystemWritableFileStream, WriteCommandType,
    WriteParams,
};

const BLOCK_SIZE: u32 = 512;

// A reservation can be released even if its Rust opening future is cancelled
// before the Web Locks callback runs. No JS promise is synchronously blocked.
#[wasm_bindgen(inline_js = "
const releasingDrives = new Map();
export function reserveDrive(name) {
    if (!globalThis.navigator?.storage?.getDirectory || !navigator.locks) {
        throw new DOMException('OPFS and Web Locks require a secure browser context', 'NotSupportedError');
    }
    let released = false;
    let unlock;
    let request;
    const ready = new Promise((resolve, reject) => {
        const acquire = () => {
            request = navigator.locks.request('xila-opfs:' + name, {ifAvailable: true}, lock => {
                if (released) {
                    reject(new DOMException('Opening was cancelled', 'AbortError'));
                    return;
                }
                if (!lock) {
                    reject(new DOMException('Disk is already open', 'NoModificationAllowedError'));
                    return;
                }
                return new Promise(release => {
                    unlock = release;
                    resolve();
                });
            }).catch(reject);
        };
        const previous = releasingDrives.get(name);
        if (previous) previous.then(acquire, acquire);
        else acquire();
    });
    // A cancelled Rust future may no longer observe rejection.
    ready.catch(() => {});
    return {ready, release() {
        released = true;
        if (request) {
            releasingDrives.set(name, request);
            request.then(() => {
                if (releasingDrives.get(name) === request) releasingDrives.delete(name);
            });
        }
        if (unlock) unlock();
    }};
}
")]
extern "C" {
    type Reservation;

    #[wasm_bindgen(catch, js_name = reserveDrive)]
    fn reserve_drive(name: &str) -> Result<Reservation, JsValue>;

    #[wasm_bindgen(method, getter)]
    fn ready(this: &Reservation) -> js_sys::Promise;

    #[wasm_bindgen(method)]
    fn release(this: &Reservation);
}

// The web-sys method does not catch an exception, so a browser without this
// method would stop the save task and `sync` would never return.
#[wasm_bindgen]
extern "C" {
    type WritableFileHandle;

    #[wasm_bindgen(method, catch, js_name = createWritable)]
    fn create_writable(
        this: &WritableFileHandle,
        options: &FileSystemCreateWritableOptions,
    ) -> Result<js_sys::Promise, JsValue>;
}

#[wasm_bindgen(module = "/src/devices/seed.js")]
extern "C" {
    #[wasm_bindgen(catch, js_name = importSeed)]
    async fn import_seed(url: &str, data: &Uint8Array) -> Result<(), JsValue>;

    #[wasm_bindgen(catch, js_name = fingerprintSeed)]
    async fn fingerprint_seed(data: &Uint8Array) -> Result<String, JsValue>;
}

struct Lease(Reservation);

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.release();
    }
}

fn map_error(value: JsValue) -> Kind {
    match value
        .dyn_ref::<DomException>()
        .map(DomException::name)
        .as_deref()
    {
        Some("QuotaExceededError") => Kind::NoSpace,
        Some("NotAllowedError" | "SecurityError") => Kind::PermissionDenied,
        Some("NotFoundError") => Kind::NotFound,
        Some("NoModificationAllowedError" | "InvalidStateError") => Kind::ResourceBusy,
        Some("NotSupportedError") => Kind::Unsupported,
        Some("TypeMismatchError") => Kind::CorruptData,
        _ => Kind::InputOutput,
    }
}

/// Size of a block in [`DirtyBlocks`]. Small file system changes touch a few
/// blocks, and a complete 16 MiB disk needs at most 256 writes.
const DIRTY_BLOCK_SIZE: usize = 64 * 1024;

/// The blocks of the cache that differ from the saved file, one bit each.
struct DirtyBlocks(Vec<u32>);

impl DirtyBlocks {
    /// No block of a disk of `size` bytes is dirty.
    fn new(size: usize) -> Self {
        Self(vec![0; size.div_ceil(DIRTY_BLOCK_SIZE).div_ceil(32)])
    }

    fn is_clean(&self) -> bool {
        self.0.iter().all(|word| *word == 0)
    }

    fn contains(&self, block: usize) -> bool {
        self.0
            .get(block / 32)
            .is_some_and(|word| word & (1 << (block % 32)) != 0)
    }

    /// Marks the blocks of a non-empty byte range.
    fn mark(&mut self, position: usize, count: usize) {
        for block in position / DIRTY_BLOCK_SIZE..=(position + count - 1) / DIRTY_BLOCK_SIZE {
            self.0[block / 32] |= 1 << (block % 32);
        }
    }

    /// Moves all the marks to `other`, which describes the same disk.
    fn move_to(&mut self, other: &mut Self) {
        for (word, other) in self.0.iter_mut().zip(&mut other.0) {
            *other |= core::mem::take(word);
        }
    }

    fn clear(&mut self) {
        self.0.fill(0);
    }

    /// Returns the first byte range of adjacent dirty blocks at or after
    /// `position`, a multiple of the block size.
    fn next_range(&self, position: usize, size: usize) -> Option<(usize, usize)> {
        let start =
            (position / DIRTY_BLOCK_SIZE..self.0.len() * 32).find(|block| self.contains(*block))?;
        let end = (start + 1..).find(|block| !self.contains(*block))?;
        Some((start * DIRTY_BLOCK_SIZE, (end * DIRTY_BLOCK_SIZE).min(size)))
    }
}

/// Opens a file of the browser storage, and creates an empty one if it is absent.
async fn open_file(name: &str) -> io_error::Result<(FileSystemFileHandle, File)> {
    let storage = web_sys::window()
        .ok_or(Kind::Unsupported)?
        .navigator()
        .storage();
    let directory = JsFuture::from(storage.get_directory())
        .await
        .map_err(map_error)?
        .dyn_into::<FileSystemDirectoryHandle>()
        .map_err(map_error)?;
    let options = FileSystemGetFileOptions::new();
    options.set_create(true);
    let handle = JsFuture::from(directory.get_file_handle_with_options(name, &options))
        .await
        .map_err(map_error)?
        .dyn_into::<FileSystemFileHandle>()
        .map_err(map_error)?;
    let file = JsFuture::from(handle.get_file())
        .await
        .map_err(map_error)?
        .dyn_into::<File>()
        .map_err(map_error)?;
    Ok((handle, file))
}

struct Persistence {
    name: String,
    /// The changes since the start of the last save.
    dirty: DirtyBlocks,
    _lease: Lease,
}

struct Inner {
    data: Uint8Array,
    persistence: Option<Persistence>,
}

// SAFETY: this module rejects atomics-enabled WASM; all JS objects and device
// operations stay on the single browser thread. Cache access is also guarded.
unsafe impl Send for Inner {}
unsafe impl Sync for Inner {}

struct State {
    inner: MutexMountWrapper<CriticalSectionRawMutex, Inner>,
    /// Locked during a save. The blocks of a running or a failed save.
    unsaved: Mutex<CriticalSectionRawMutex, DirtyBlocks>,
    accepting_writes: AtomicBool,
}

impl State {
    async fn sync(&self) -> io_error::Result<()> {
        let mut unsaved = self.unsaved.lock().await;
        let name = {
            let inner = self.inner.try_get()?;
            let Some(persistence) = &inner.persistence else {
                return Ok(());
            };
            if persistence.dirty.is_clean() && unsaved.is_clean() {
                return Ok(());
            }
            persistence.name.clone()
        };
        let (handle, file) = open_file(&name).await?;

        let (changes, complete) = {
            let mut inner = self.inner.try_get()?;
            let Inner { data, persistence } = &mut *inner;
            let persistence = persistence.as_mut().ok_or(Kind::InvalidState)?;
            let size = data.length() as usize;
            // Later writes mark their blocks again and need another save. Copy
            // all the changes now, so that the file has one consistent state.
            // A failed save keeps the marks in `unsaved`.
            persistence.dirty.move_to(&mut unsaved);
            // Something outside this page can remove or cut the file. The
            // blocks that did not change are then only in the cache.
            if file.size() != size as f64 {
                unsaved.mark(0, size);
            }
            let mut changes = Vec::new();
            let mut position = 0;
            while let Some((start, end)) = unsaved.next_range(position, size) {
                changes.push((start, data.slice(start as u32, end as u32)));
                position = end.next_multiple_of(DIRTY_BLOCK_SIZE);
            }
            let complete =
                matches!(changes.as_slice(), [(0, bytes)] if bytes.length() as usize == size);
            (changes, complete)
        };

        Self::write_changes(&handle, &changes, complete).await?;
        unsaved.clear();
        Ok(())
    }

    /// Writes the changes over a copy of the saved file, then replaces the file.
    /// A `complete` disk needs no copy: a rebuilt disk can be smaller than the file.
    async fn write_changes(
        handle: &FileSystemFileHandle,
        changes: &[(usize, Uint8Array)],
        complete: bool,
    ) -> io_error::Result<()> {
        let options = FileSystemCreateWritableOptions::new();
        options.set_keep_existing_data(!complete);
        let writable = handle
            .unchecked_ref::<WritableFileHandle>()
            .create_writable(&options)
            .map_err(map_error)?;
        let stream = JsFuture::from(writable)
            .await
            .map_err(map_error)?
            .dyn_into::<FileSystemWritableFileStream>()
            .map_err(map_error)?;

        let result = async {
            for (position, bytes) in changes {
                let parameters = WriteParams::new(WriteCommandType::Write);
                parameters.set_position(Some(*position as f64));
                parameters.set_data(bytes);
                JsFuture::from(
                    stream
                        .write_with_write_params(&parameters)
                        .map_err(map_error)?,
                )
                .await
                .map_err(map_error)?;
            }
            // Closing, not writing, commits the replacement file atomically.
            JsFuture::from(stream.close()).await.map_err(map_error)?;
            Ok(())
        }
        .await;

        if result.is_err() {
            let _ = JsFuture::from(stream.abort()).await;
        }
        result
    }
}

pub struct DriveDevice(Arc<State>, bool);

impl DriveDevice {
    fn validate_size(size: usize) -> io_error::Result<()> {
        if size == 0 || !size.is_multiple_of(BLOCK_SIZE as usize) || size > isize::MAX as usize {
            return Err(Kind::InvalidArgument);
        }
        Ok(())
    }

    fn from_cache(data: Uint8Array, persistence: Option<Persistence>, is_new: bool) -> Self {
        let size = data.length() as usize;
        Self(
            Arc::new(State {
                inner: MutexMountWrapper::new_mounted(Inner { data, persistence }),
                unsaved: Mutex::new(DirtyBlocks::new(size)),
                accepting_writes: AtomicBool::new(true),
            }),
            is_new,
        )
    }

    /// Load a fresh image into memory without opening browser storage or
    /// acquiring a Web Lock. Each drive has its own independent cache.
    pub async fn new_memory_from_seed(size: usize, seed_url: &str) -> io_error::Result<Self> {
        Self::validate_size(size)?;
        let data = Uint8Array::new_with_length(size as u32);
        import_seed(seed_url, &data).await.map_err(map_error)?;
        Ok(Self::from_cache(data, None, true))
    }

    /// Hash the bytes in a fresh memory drive before mounting or modifying it.
    pub async fn seed_fingerprint(&self) -> io_error::Result<String> {
        let data = self.0.inner.try_get()?.data.clone();
        fingerprint_seed(&data).await.map_err(map_error)
    }

    /// Open a persistent disk, using this memory image for a new disk or an
    /// explicitly requested rebuild. A rebuild replaces the committed image
    /// only when the caller successfully saves the replacement with `sync`.
    pub async fn into_persistent(self, name: &Path, rebuild: bool) -> io_error::Result<Self> {
        let data = self.0.inner.try_get()?.data.clone();
        Self::open_persistent(name, data.length() as usize, Some(data), rebuild).await
    }

    /// Open a fixed-size OPFS disk. `name` must be a single filename and `size`
    /// a nonzero multiple of 512. A nonempty image must already have this size.
    /// Opening does not erase or resize an existing disk.
    pub async fn new(name: &Path, size: usize) -> io_error::Result<Self> {
        Self::validate_size(size)?;
        Self::open_persistent(name, size, None, false).await
    }

    async fn open_persistent(
        name: &Path,
        size: usize,
        seed: Option<Uint8Array>,
        rebuild: bool,
    ) -> io_error::Result<Self> {
        let name = name.as_str();
        if name.is_empty() || matches!(name, "." | "..") || name.contains(['/', '\\', '\0']) {
            return Err(Kind::InvalidPath);
        }

        let lease = Lease(reserve_drive(name).map_err(map_error)?);
        JsFuture::from(lease.0.ready()).await.map_err(map_error)?;

        let (_, file) = open_file(name).await?;
        let is_new = rebuild || file.size() == 0.0;
        let data = if is_new {
            seed.unwrap_or_else(|| Uint8Array::new_with_length(size as u32))
        } else {
            if file.size() != size as f64 {
                return Err(Kind::InvalidArgument);
            }
            Uint8Array::new(
                &JsFuture::from(file.array_buffer())
                    .await
                    .map_err(map_error)?,
            )
        };

        let mut dirty = DirtyBlocks::new(size);
        if is_new {
            dirty.mark(0, size);
        }
        Ok(Self::from_cache(
            data,
            Some(Persistence {
                name: name.into(),
                dirty,
                _lease: lease,
            }),
            is_new,
        ))
    }

    /// Import a reference image into an uncommitted cache only for an absent
    /// or zero-byte disk. The caller must validate/mount it before `sync`.
    /// Existing disks never fetch a reference image.
    pub async fn new_seeded(name: &Path, size: usize, seed_url: &str) -> io_error::Result<Self> {
        let drive = Self::new(name, size).await?;
        if drive.is_new() {
            let data = drive.0.inner.try_get()?.data.clone();
            import_seed(seed_url, &data).await.map_err(map_error)?;
        }
        Ok(drive)
    }

    /// Abandon the cache without committing it and release the disk lease.
    /// Intended for startup failures before the filesystem becomes usable.
    /// Unlike `unmount`, this explicitly discards unsaved changes. A running
    /// save must finish first; this never races an OPFS commit.
    pub fn discard_unsaved(&self) -> io_error::Result<()> {
        let _save = self.0.unsaved.try_lock().map_err(|_| Kind::ResourceBusy)?;
        self.0.inner.unmount()
    }

    /// Whether the cache started fresh, from a seed or an empty disk,
    /// rather than from an existing installation. Saves do not change this.
    pub const fn is_new(&self) -> bool {
        self.1
    }

    /// Commit the changed blocks to OPFS, or return a storage error. The file
    /// always holds one consistent state of the cache.
    /// Writes made during this save remain dirty for the next call. Saves keep
    /// running if the waiting future is cancelled, retaining the lease and save
    /// mutex until completion. Dropping the device does not save dirty data.
    /// On a memory drive this does nothing.
    pub async fn sync(&self) -> io_error::Result<()> {
        if self.0.inner.try_get()?.persistence.is_none() {
            return Ok(());
        }
        let completion = Arc::new(Signal::<CriticalSectionRawMutex, io_error::Result<()>>::new());
        let state = self.0.clone();
        let result = completion.clone();
        spawn_local(async move {
            result.signal(state.sync().await);
        });
        completion.wait().await
    }

    /// Temporarily reject writes so the browser host can safely save and
    /// release this disk before switching to another image.
    pub fn stop_writes(&self) {
        self.0.accepting_writes.store(false, Ordering::Release);
    }

    /// Resume writes when a requested disk switch could not be saved.
    pub fn resume_writes(&self) {
        self.0.accepting_writes.store(true, Ordering::Release);
    }
}

impl DirectBaseOperations for DriveDevice {
    fn read(
        &self,
        _cx: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        position: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| {
            let inner = self.0.inner.try_get()?;
            let position = u32::try_from(position).map_err(|_| Kind::InvalidArgument)?;
            let size = inner.data.length();
            if position > size {
                return Err(Kind::InvalidArgument);
            }
            let count = buffer.len().min((size - position) as usize);
            inner
                .data
                .subarray(position, position + count as u32)
                .copy_to(&mut buffer[..count]);
            Ok(count)
        })
    }

    fn write(
        &self,
        _cx: &mut core::task::Context<'_>,
        buffer: &[u8],
        position: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| {
            if !self.0.accepting_writes.load(Ordering::Acquire) {
                return Err(Kind::ResourceBusy);
            }
            let mut inner = self.0.inner.try_get()?;
            let position = u32::try_from(position).map_err(|_| Kind::InvalidArgument)?;
            let size = inner.data.length();
            if position > size {
                return Err(Kind::InvalidArgument);
            }
            let count = buffer.len().min((size - position) as usize);
            if count != 0 {
                inner
                    .data
                    .subarray(position, position + count as u32)
                    .copy_from(&buffer[..count]);
                if let Some(persistence) = &mut inner.persistence {
                    persistence.dirty.mark(position as usize, count);
                }
            }
            Ok(count)
        })
    }

    fn set_position(&self, current: Size, position: &Position) -> io_error::Result<Size> {
        let inner = self.0.inner.try_get()?;
        file_system::block_device::set_position(current, position, inner.data.length() as Size)
    }

    /// Cache-only flush. OPFS durability requires awaiting `sync()`.
    fn flush(&self, _cx: &mut core::task::Context<'_>) -> core::task::Poll<io_error::Result<()>> {
        file_system::ready(|| {
            let _inner = self.0.inner.try_get()?;
            Ok(())
        })
    }

    fn control(
        &self,
        _cx: &mut core::task::Context<'_>,
        command: ControlCommandIdentifier,
        _: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> core::task::Poll<io_error::Result<()>> {
        file_system::ready(|| {
            let inner = self.0.inner.try_get()?;
            match command {
                GET_BLOCK_SIZE::IDENTIFIER => *GET_BLOCK_SIZE::cast_output(output)? = BLOCK_SIZE,
                GET_BLOCK_COUNT::IDENTIFIER => {
                    *GET_BLOCK_COUNT::cast_output(output)? =
                        (inner.data.length() / BLOCK_SIZE) as Size;
                }
                _ => return Err(Kind::Unsupported),
            }
            Ok(())
        })
    }
}

impl MountOperations for DriveDevice {
    /// Unmount only a clean cache when no save is running. Await `sync()` first.
    fn unmount(&self) -> io_error::Result<()> {
        let unsaved = self.0.unsaved.try_lock().map_err(|_| Kind::ResourceBusy)?;
        {
            let inner = self.0.inner.try_get()?;
            if !unsaved.is_clean()
                || inner
                    .persistence
                    .as_ref()
                    .is_some_and(|persistence| !persistence.dirty.is_clean())
            {
                return Err(Kind::ResourceBusy);
            }
        }
        self.0.inner.unmount()
    }
}

impl DirectBlockDevice for DriveDevice {}

pub use host_block_device::FileDrive;

#[cfg(test)]
mod tests {
    use super::*;
    use file_system::implement_block_device_tests;

    fn create_test_device() -> FileDrive {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);

        let id = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "xila-file-drive-device-test-{}-{id}.img",
            std::process::id()
        ));
        std::fs::File::create_new(&path)
            .unwrap()
            .set_len(16 * 1024 * 1024)
            .unwrap();
        let device = FileDrive::open(&path).unwrap();
        // Windows refuses to remove an open file.
        let _ = std::fs::remove_file(path);
        device
    }

    implement_block_device_tests!(create_test_device());
}

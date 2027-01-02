use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Minimum file size (4 MiB) before engaging block-level delta synchronization.
pub const DELTA_MIN_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Default fixed block size (1 MiB) for BLAKE3 block-level delta comparison.
pub const DEFAULT_BLOCK_SIZE: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeltaStats {
    pub total_blocks: u64,
    pub changed_blocks: u64,
    pub bytes_written: u64,
    pub bytes_saved: u64,
    pub content_hash: String,
}

/// Computes fixed-size BLAKE3 block digests for an existing file.
pub fn compute_block_hashes(path: &Path, block_size: usize) -> io::Result<Vec<[u8; 32]>> {
    let mut file = File::open(path)?;
    let mut hashes = Vec::new();
    let mut buf = vec![0u8; block_size.max(4096)];
    loop {
        let n = read_full(&mut file, &mut buf)?;
        if n == 0 {
            break;
        }
        hashes.push(*blake3::hash(&buf[..n]).as_bytes());
    }
    Ok(hashes)
}

/// Crash-safe block-level delta sync (P0-08):
/// Compares fixed-size BLAKE3 block hashes between `source_path` and `target_path`,
/// reconstructs unchanged blocks from `target_path` + changed blocks from `source_path`
/// into a unique sibling temp file, fsyncs, and atomically replaces `target_path`.
/// A power loss or crash mid-transfer leaves `target_path` completely intact.
pub fn sync_file_delta(
    source_path: &Path,
    target_path: &Path,
    block_size: usize,
) -> io::Result<DeltaStats> {
    sync_file_delta_verified(source_path, target_path, block_size, None, None)
}

/// Verified & cancellable variant of `sync_file_delta` (W02, P1-18):
/// checks `cancel_flag` during reconstruction and verifies the streamed source BLAKE3 hash
/// matches `expected_src_hash` BEFORE atomically replacing `target_path`.
pub fn sync_file_delta_verified(
    source_path: &Path,
    target_path: &Path,
    block_size: usize,
    expected_src_hash: Option<&str>,
    cancel_flag: Option<&std::sync::atomic::AtomicBool>,
) -> io::Result<DeltaStats> {
    use std::sync::atomic::Ordering;
    let bs = block_size.max(4096);
    let target_hashes = compute_block_hashes(target_path, bs)?;
    let src_meta = fs::metadata(source_path)?;
    let src_len = src_meta.len();
    let dst_len = fs::metadata(target_path)?.len();

    let parent = target_path.parent().unwrap_or_else(|| Path::new("."));
    let tmp_name = format!(
        "{}delta-{}",
        synvero_core::TEMP_FILE_PREFIX,
        uuid::Uuid::new_v4()
    );
    let tmp_path = parent.join(tmp_name);

    let mut src = File::open(source_path)?;
    let mut old_dst = File::open(target_path)?;
    let mut staged = File::create(&tmp_path)?;

    let result: io::Result<DeltaStats> = (|| {
        let mut src_buf = vec![0u8; bs];
        let mut dst_buf = vec![0u8; bs];
        let mut full_hasher = blake3::Hasher::new();
        let mut total_blocks = 0u64;
        let mut changed_blocks = 0u64;
        let mut bytes_written = 0u64;
        let mut bytes_saved = 0u64;
        let mut block_idx = 0usize;

        loop {
            if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                return Err(io::Error::other("sync cancelled by user"));
            }
            let n = read_full(&mut src, &mut src_buf)?;
            if n == 0 {
                break;
            }
            total_blocks += 1;
            full_hasher.update(&src_buf[..n]);
            let src_hash = *blake3::hash(&src_buf[..n]).as_bytes();
            let offset = (block_idx as u64) * (bs as u64);
            let unchanged = target_hashes.get(block_idx) == Some(&src_hash)
                && offset.saturating_add(n as u64) <= dst_len;

            if unchanged {
                old_dst.seek(SeekFrom::Start(offset))?;
                let rn = read_full(&mut old_dst, &mut dst_buf[..n])?;
                if rn == n && *blake3::hash(&dst_buf[..n]).as_bytes() == src_hash {
                    staged.write_all(&dst_buf[..n])?;
                    bytes_saved += n as u64;
                } else {
                    staged.write_all(&src_buf[..n])?;
                    changed_blocks += 1;
                    bytes_written += n as u64;
                }
            } else {
                staged.write_all(&src_buf[..n])?;
                changed_blocks += 1;
                bytes_written += n as u64;
            }
            block_idx += 1;
        }

        staged.sync_all()?;
        let staged_len = staged.metadata()?.len();
        if staged_len != src_len {
            return Err(io::Error::other(format!(
                "staged delta size mismatch: expected {src_len}, got {staged_len}"
            )));
        }
        let content_hash = full_hasher.finalize().to_hex().to_string();
        if let Some(exp_h) = expected_src_hash {
            if content_hash != exp_h {
                return Err(io::Error::other(format!(
                    "Source file content hash changed during delta sync (expected {exp_h}, actual {content_hash}); aborting before publish"
                )));
            }
        }
        if let Ok(mtime) = src_meta.modified() {
            staged.set_modified(mtime)?;
        }
        drop(staged);
        drop(old_dst);

        atomic_replace_file(&tmp_path, target_path)?;

        Ok(DeltaStats {
            total_blocks,
            changed_blocks,
            bytes_written,
            bytes_saved,
            content_hash,
        })
    })();

    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

#[cfg(not(windows))]
fn atomic_replace_file(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

#[cfg(windows)]
fn atomic_replace_file(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(lpExistingFileName: *const u16, lpNewFileName: *const u16, dwFlags: u32) -> i32;
    }
    let from_w: Vec<u16> = from.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let to_w: Vec<u16> = to.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let ok = unsafe {
        MoveFileExW(
            from_w.as_ptr(),
            to_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn read_full(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        match reader.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn delta_sync_writes_only_changed_blocks_and_matches_bytes() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("container.img");
        let dst = dir.path().join("container_dst.img");

        let mut initial = vec![0x41u8; 32 * 1024]; // 8 blocks of 4 KiB
        fs::write(&dst, &initial).unwrap();

        // Modify only block #3 (offset 12 KiB)
        initial[12 * 1024 + 5] = 0xFF;
        fs::write(&src, &initial).unwrap();

        let stats = sync_file_delta(&src, &dst, 4096).unwrap();
        assert_eq!(stats.total_blocks, 8);
        assert_eq!(stats.changed_blocks, 1);
        assert_eq!(stats.bytes_written, 4096);
        assert_eq!(stats.bytes_saved, 7 * 4096);
        assert_eq!(fs::read(&dst).unwrap(), initial);
        assert_eq!(stats.content_hash, blake3::hash(&initial).to_hex().as_str());
    }
}

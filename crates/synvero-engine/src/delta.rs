use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Minimum file size (4 MiB) before engaging block-level delta synchronization.
pub const DELTA_MIN_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Default fixed block size (1 MiB) for BLAKE3 block-level delta comparison.
pub const DEFAULT_BLOCK_SIZE: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeltaStats {
    pub total_blocks: u64,
    pub changed_blocks: u64,
    pub bytes_written: u64,
    pub bytes_saved: u64,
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

/// Synchronizes `source_path` to `target_path` by comparing BLAKE3 hashes of fixed-size
/// blocks and only writing changed blocks into `target_path`, reducing network I/O for
/// large container/image/database files.
pub fn sync_file_delta(
    source_path: &Path,
    target_path: &Path,
    block_size: usize,
) -> io::Result<DeltaStats> {
    let bs = block_size.max(4096);
    let target_hashes = compute_block_hashes(target_path, bs)?;
    let src_meta = fs::metadata(source_path)?;
    let src_len = src_meta.len();

    let mut src = File::open(source_path)?;
    let mut dst = fs::OpenOptions::new().read(true).write(true).open(target_path)?;

    let mut buf = vec![0u8; bs];
    let mut total_blocks = 0u64;
    let mut changed_blocks = 0u64;
    let mut bytes_written = 0u64;
    let mut bytes_saved = 0u64;
    let mut block_idx = 0usize;

    loop {
        let n = read_full(&mut src, &mut buf)?;
        if n == 0 {
            break;
        }
        total_blocks += 1;
        let src_hash = *blake3::hash(&buf[..n]).as_bytes();
        let unchanged = target_hashes.get(block_idx) == Some(&src_hash)
            && ((block_idx as u64) * (bs as u64) + (n as u64) <= dst.metadata()?.len());

        if unchanged {
            bytes_saved += n as u64;
        } else {
            let offset = (block_idx as u64) * (bs as u64);
            dst.seek(SeekFrom::Start(offset))?;
            dst.write_all(&buf[..n])?;
            changed_blocks += 1;
            bytes_written += n as u64;
        }
        block_idx += 1;
    }

    dst.set_len(src_len)?;
    dst.sync_all()?;
    if let Ok(mtime) = src_meta.modified() {
        let _ = dst.set_modified(mtime);
    }

    Ok(DeltaStats {
        total_blocks,
        changed_blocks,
        bytes_written,
        bytes_saved,
    })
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
    }
}

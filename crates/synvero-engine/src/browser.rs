use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use directories::UserDirs;
use synvero_core::{ArchivedVersionEntry, DirectoryEntry, QuickFolderEntry, DEFAULT_VERSIONS_DIR};
use synvero_storage::{Endpoint, LocalEndpoint};
use walkdir::WalkDir;

/// Returns quick-access folders for the embedded Folder Explorer:
/// OS user folders, mounted drives, and recent NAS/UNC roots from existing jobs.
pub fn get_quick_folders(recent_paths: &[String]) -> Vec<QuickFolderEntry> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();

    let mut push = |label: String, path: PathBuf, kind: &str| {
        let s = path.display().to_string();
        if path.exists() && seen.insert(s.clone()) {
            out.push(QuickFolderEntry {
                label,
                path: s,
                kind: kind.to_string(),
            });
        }
    };

    if let Some(ud) = UserDirs::new() {
        if let Some(p) = ud.document_dir() {
            push("Documents".into(), p.to_path_buf(), "user");
        }
        if let Some(p) = ud.picture_dir() {
            push("Pictures".into(), p.to_path_buf(), "user");
        }
        if let Some(p) = ud.desktop_dir() {
            push("Desktop".into(), p.to_path_buf(), "user");
        }
        if let Some(p) = ud.download_dir() {
            push("Downloads".into(), p.to_path_buf(), "user");
        }
        push("Home".into(), ud.home_dir().to_path_buf(), "user");
    }

    #[cfg(windows)]
    {
        for letter in b'C'..=b'Z' {
            let root = format!("{}:\\", letter as char);
            let p = PathBuf::from(&root);
            if p.exists() {
                push(format!("{}:", letter as char), p, "drive");
            }
        }
    }

    #[cfg(not(windows))]
    {
        push("/".into(), PathBuf::from("/"), "drive");
        let mnt = PathBuf::from("/mnt");
        if mnt.exists() {
            push("/mnt".into(), mnt, "drive");
        }
    }

    for raw in recent_paths {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let p = PathBuf::from(trimmed);
        if p.exists() && seen.insert(trimmed.to_string()) {
            let label = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| trimmed.to_string());
            out.push(QuickFolderEntry {
                label,
                path: trimmed.to_string(),
                kind: "recent".to_string(),
            });
        }
    }

    out
}

/// Lists immediate readable child directories and files of `path` for the inline Explorer.
/// If `path` points to a file, lists its parent directory so the user can switch files/folders.
pub fn list_subdirectories(path: &str) -> Result<Vec<DirectoryEntry>, String> {
    let raw = Path::new(path);
    let dir = if raw.is_file() {
        raw.parent().unwrap_or(raw)
    } else {
        raw
    };
    let read_dir = fs::read_dir(dir).map_err(|e| format!("Cannot read '{}': {e}", dir.display()))?;

    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in read_dir.flatten() {
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let name = entry.file_name().to_string_lossy().to_string();
        if name.eq_ignore_ascii_case("$RECYCLE.BIN")
            || name.eq_ignore_ascii_case("System Volume Information")
            || name == DEFAULT_VERSIONS_DIR
            || name == synvero_core::TARGET_MARKER_FILENAME
        {
            continue;
        }
        let item = DirectoryEntry {
            name,
            path: entry.path().display().to_string(),
            is_dir: meta.is_dir(),
        };
        if meta.is_dir() {
            dirs.push(item);
        } else if meta.is_file() {
            files.push(item);
        }
    }

    dirs.sort_by_key(|a| a.name.to_lowercase());
    files.sort_by_key(|a| a.name.to_lowercase());
    files.truncate(250);
    dirs.extend(files);
    Ok(dirs)
}

/// Lists archived file versions stored under `<target_root>/<versions_folder>`.
pub fn list_archived_versions(
    target_root: &str,
    versions_folder: &str,
) -> Vec<ArchivedVersionEntry> {
    let folder = versions_folder.trim().trim_matches(['/', '\\']);
    let folder = if folder.is_empty() {
        DEFAULT_VERSIONS_DIR
    } else {
        folder
    };
    let versions_root = Path::new(target_root).join(folder);
    if !versions_root.is_dir() {
        return Vec::new();
    }

    let mut items = Vec::new();
    for dent in WalkDir::new(&versions_root).follow_links(false).into_iter().flatten() {
        if !dent.file_type().is_file() {
            continue;
        }
        let Ok(rel) = dent.path().strip_prefix(&versions_root) else {
            continue;
        };
        let archived_rel = rel.to_string_lossy().replace('\\', "/");
        let original_rel = infer_original_relative_path(&archived_rel);
        let meta = match dent.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let archived_at_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        items.push(ArchivedVersionEntry {
            relative_path: original_rel,
            archived_relative_path: archived_rel,
            size: meta.len(),
            archived_at_ms,
        });
    }

    items.sort_by_key(|a| std::cmp::Reverse(a.archived_at_ms));
    items
}

/// Restores an archived version from `<target_root>/<versions_folder>/<archived_rel>`
/// atomically back to `<target_root>/<original_rel>`.
pub fn restore_archived_version(
    target_root: &str,
    versions_folder: &str,
    archived_relative_path: &str,
    original_relative_path: &str,
) -> Result<(), String> {
    let folder = versions_folder.trim().trim_matches(['/', '\\']);
    let folder = if folder.is_empty() {
        DEFAULT_VERSIONS_DIR
    } else {
        folder
    };
    let versions_ep = LocalEndpoint::new(Path::new(target_root).join(folder));
    let target_ep = LocalEndpoint::new(target_root);

    let (mut reader, modified_ms) = versions_ep
        .open_read(archived_relative_path)
        .map_err(|e| e.to_string())?;
    target_ep
        .write_atomic(original_relative_path, &mut *reader, modified_ms)
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Strips the `.YYYYMMDD-HHMMSS-mmm` timestamp inserted by versioning from a filename.
fn infer_original_relative_path(archived_rel: &str) -> String {
    let (dir, name) = match archived_rel.rsplit_once('/') {
        Some((d, f)) => (Some(d), f),
        None => (None, archived_rel),
    };
    let parts: Vec<&str> = name.split('.').collect();
    let restored_name = if parts.len() >= 3 && is_version_stamp(parts[parts.len() - 2]) {
        let mut kept = parts[..parts.len() - 2].to_vec();
        kept.push(parts[parts.len() - 1]);
        kept.join(".")
    } else if parts.len() >= 2 && is_version_stamp(parts[parts.len() - 1]) {
        parts[..parts.len() - 1].join(".")
    } else {
        name.to_string()
    };

    match dir {
        Some(d) => format!("{d}/{restored_name}"),
        None => restored_name,
    }
}

fn is_version_stamp(s: &str) -> bool {
    // Format: YYYYMMDD-HHMMSS-mmm (19 chars) with optional `-N` collision suffix.
    let Some(base) = s.get(..19) else {
        return false;
    };
    let valid_base = base.as_bytes()[8] == b'-'
        && base.as_bytes()[15] == b'-'
        && base
            .bytes()
            .enumerate()
            .all(|(i, b)| i == 8 || i == 15 || b.is_ascii_digit());
    if !valid_base {
        return false;
    }
    let rest = &s[19..];
    rest.is_empty()
        || rest
            .strip_prefix('-')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_original_path_from_version_stamp() {
        assert_eq!(
            infer_original_relative_path("docs/report.20261225-210500-123.pdf"),
            "docs/report.pdf"
        );
        assert_eq!(
            infer_original_relative_path("docs/report.20261225-210500-123-1.pdf"),
            "docs/report.pdf"
        );
        assert_eq!(
            infer_original_relative_path("notes.20261225-210500-123"),
            "notes"
        );
    }
}

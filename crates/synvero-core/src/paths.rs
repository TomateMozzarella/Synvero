use thiserror::Error;

pub const TARGET_MARKER_FILENAME: &str = ".synvero-target";
pub const TEMP_FILE_PREFIX: &str = ".synvero.tmp.";
pub const DEFAULT_VERSIONS_DIR: &str = ".synvero-versions";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PathError {
    #[error("relative path must not be empty")]
    Empty,
    #[error("relative path must not be absolute: {0}")]
    Absolute(String),
    #[error("relative path must not contain parent traversal ('..'): {0}")]
    Traversal(String),
    #[error("relative path contains invalid NUL character")]
    InvalidCharacter,
}

/// Normalizes a relative path to forward-slash separated segments and rejects traversal.
pub fn normalize_relative_path(raw: &str) -> Result<String, PathError> {
    if raw.contains('\0') {
        return Err(PathError::InvalidCharacter);
    }

    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(PathError::Empty);
    }

    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err(PathError::Absolute(raw.to_string()));
    }

    // Reject Windows drive prefix like C:\foo or C:foo
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(PathError::Absolute(raw.to_string()));
    }

    let mut segments = Vec::new();
    for part in trimmed.split(['/', '\\']) {
        match part {
            "" | "." => continue,
            ".." => return Err(PathError::Traversal(raw.to_string())),
            other => segments.push(other),
        }
    }

    if segments.is_empty() {
        return Err(PathError::Empty);
    }

    Ok(segments.join("/"))
}

/// Returns true for Synvero internal metadata/temp/versioning files that must never be synced.
pub fn is_internal_artifact(relative_path: &str) -> bool {
    if relative_path
        .split('/')
        .any(|segment| segment == DEFAULT_VERSIONS_DIR)
    {
        return true;
    }
    let file_name = relative_path.rsplit('/').next().unwrap_or(relative_path);
    file_name == TARGET_MARKER_FILENAME || file_name.starts_with(TEMP_FILE_PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_windows_and_unix_paths() {
        assert_eq!(
            normalize_relative_path(r"docs\2026\report.pdf").unwrap(),
            "docs/2026/report.pdf"
        );
        assert_eq!(
            normalize_relative_path("./photos//holiday/img.jpg").unwrap(),
            "photos/holiday/img.jpg"
        );
    }

    #[test]
    fn rejects_traversal_and_absolute_paths() {
        assert!(matches!(
            normalize_relative_path("../secret.txt"),
            Err(PathError::Traversal(_))
        ));
        assert!(matches!(
            normalize_relative_path(r"a\..\b"),
            Err(PathError::Traversal(_))
        ));
        assert!(matches!(
            normalize_relative_path("/etc/passwd"),
            Err(PathError::Absolute(_))
        ));
        assert!(matches!(
            normalize_relative_path(r"C:\Users\demo"),
            Err(PathError::Absolute(_))
        ));
    }

    #[test]
    fn detects_internal_artifacts() {
        assert!(is_internal_artifact(".synvero-target"));
        assert!(is_internal_artifact("sub/.synvero.tmp.abc123"));
        assert!(!is_internal_artifact("notes/synvero.txt"));
    }
}

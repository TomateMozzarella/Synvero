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

/// Returns true only for unambiguous transient lock or in-progress download files
/// (Microsoft Office `~$*`, LibreOffice `.~lock.*#`, Word `~WRL*.tmp`, browser
/// `*.crdownload` / `*.part` / `*.opdownload`) so real user files are never excluded.
pub fn is_transient_lock_or_temp(relative_path: &str) -> bool {
    let file_name = relative_path.rsplit('/').next().unwrap_or(relative_path);
    if file_name.starts_with("~$") {
        return true;
    }
    if file_name.starts_with(".~lock.") && file_name.ends_with('#') {
        return true;
    }
    let lower = file_name.to_ascii_lowercase();
    if lower.starts_with("~wrl") && lower.ends_with(".tmp") {
        return true;
    }
    lower.ends_with(".crdownload")
        || lower.ends_with(".part")
        || lower.ends_with(".opdownload")
}

/// Expands path macros such as `%USERPROFILE%`, `%HOME%`, `%DATE%`, `%TIME%`,
/// `%YEAR%`, `%MONTH%`, `%DAY%`, `%COMPUTERNAME%`, and environment variables (`%VAR%`).
pub fn expand_path_macros(raw: &str) -> String {
    if !raw.contains('%') {
        return raw.to_string();
    }
    let now = chrono::Local::now();
    let date_str = now.format("%Y-%m-%d").to_string();
    let time_str = now.format("%H-%M-%S").to_string();
    let year_str = now.format("%Y").to_string();
    let month_str = now.format("%m").to_string();
    let day_str = now.format("%d").to_string();
    let home_str = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    let host_str = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();

    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let mut token = String::new();
        let mut closed = false;
        for next in chars.by_ref() {
            if next == '%' {
                closed = true;
                break;
            }
            token.push(next);
        }
        if !closed || token.is_empty() {
            out.push('%');
            out.push_str(&token);
            if closed {
                out.push('%');
            }
            continue;
        }
        let upper = token.to_ascii_uppercase();
        let replacement = match upper.as_str() {
            "DATE" => Some(date_str.clone()),
            "TIME" => Some(time_str.clone()),
            "YEAR" => Some(year_str.clone()),
            "MONTH" => Some(month_str.clone()),
            "DAY" => Some(day_str.clone()),
            "USERPROFILE" | "HOME" if !home_str.is_empty() => Some(home_str.clone()),
            "COMPUTERNAME" | "HOSTNAME" if !host_str.is_empty() => Some(host_str.clone()),
            _ => std::env::var(&token).ok().or_else(|| std::env::var(&upper).ok()),
        };
        if let Some(val) = replacement {
            out.push_str(&val);
        } else {
            out.push('%');
            out.push_str(&token);
            out.push('%');
        }
    }
    out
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

    #[test]
    fn expands_date_and_unknown_macros_safely() {
        let expanded = expand_path_macros(r"\\NAS\Backups\%DATE%\%UNKNOWN_MACRO_XYZ%");
        assert!(!expanded.contains("%DATE%"));
        assert!(expanded.contains("%UNKNOWN_MACRO_XYZ%"));
    }
}

use globset::{Glob, GlobSet, GlobSetBuilder};
use thiserror::Error;

use crate::model::FilterConfig;
use crate::paths::{is_internal_artifact, is_transient_lock_or_temp};

#[derive(Debug, Error)]
pub enum FilterError {
    #[error("invalid glob pattern '{pattern}': {source}")]
    InvalidGlob {
        pattern: String,
        #[source]
        source: globset::Error,
    },
}

#[derive(Debug, Clone)]
pub struct PathFilter {
    include: Option<GlobSet>,
    exclude: Option<GlobSet>,
    /// Negated exclude rules (`!pattern`) that re-include an otherwise excluded file.
    unexclude: Option<GlobSet>,
    ignored_root_dir: Option<String>,
    ignore_temp_lock_files: bool,
}

impl PathFilter {
    pub fn from_config(config: &FilterConfig) -> Result<Self, FilterError> {
        Self::from_config_with_ignore_lines(config, &[])
    }

    /// Builds a `PathFilter` combining job config globs with optional `.synveroignore` lines.
    /// Supports `#` comments and `!pattern` negation rules.
    pub fn from_config_with_ignore_lines(
        config: &FilterConfig,
        ignore_lines: &[String],
    ) -> Result<Self, FilterError> {
        let include = build_globset(&config.include_globs)?;

        let mut exclude_patterns = Vec::new();
        let mut unexclude_patterns = Vec::new();

        for raw in config.exclude_globs.iter().chain(ignore_lines.iter()) {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if let Some(neg) = trimmed.strip_prefix('!') {
                let neg = neg.trim();
                if !neg.is_empty() {
                    unexclude_patterns.push(neg.to_string());
                }
            } else {
                exclude_patterns.push(trimmed.to_string());
            }
        }

        let exclude = build_globset(&exclude_patterns)?;
        let unexclude = build_globset(&unexclude_patterns)?;
        Ok(Self {
            include,
            exclude,
            unexclude,
            ignored_root_dir: None,
            ignore_temp_lock_files: config.ignore_temp_lock_files,
        })
    }

    pub fn with_ignored_root_dir(mut self, dir: Option<String>) -> Self {
        self.ignored_root_dir = dir
            .map(|d| d.trim().trim_matches(['/', '\\']).to_string())
            .filter(|d| !d.is_empty());
        self
    }

    pub fn allows(&self, relative_path: &str) -> bool {
        if is_internal_artifact(relative_path) {
            return false;
        }

        if self.ignore_temp_lock_files && is_transient_lock_or_temp(relative_path) {
            return false;
        }

        if let Some(root_dir) = &self.ignored_root_dir {
            if relative_path == root_dir
                || relative_path
                    .strip_prefix(root_dir.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
            {
                return false;
            }
        }

        let file_name = relative_path.rsplit('/').next().unwrap_or(relative_path);

        let is_unexcluded = self
            .unexclude
            .as_ref()
            .is_some_and(|set| set.is_match(relative_path) || set.is_match(file_name));

        if !is_unexcluded {
            if let Some(exclude) = &self.exclude {
                if exclude.is_match(relative_path) || exclude.is_match(file_name) {
                    return false;
                }
            }
        }

        if let Some(include) = &self.include {
            return include.is_match(relative_path) || include.is_match(file_name);
        }

        true
    }
}

fn build_globset(patterns: &[String]) -> Result<Option<GlobSet>, FilterError> {
    let cleaned: Vec<&str> = patterns
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();

    if cleaned.is_empty() {
        return Ok(None);
    }

    let mut builder = GlobSetBuilder::new();
    for pattern in cleaned {
        let glob = Glob::new(pattern).map_err(|source| FilterError::InvalidGlob {
            pattern: pattern.to_string(),
            source,
        })?;
        builder.add(glob);
    }

    let set = builder.build().map_err(|source| FilterError::InvalidGlob {
        pattern: patterns.join(", "),
        source,
    })?;
    Ok(Some(set))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_internal_and_configured_globs() {
        let filter = PathFilter::from_config(&FilterConfig {
            include_globs: vec![],
            exclude_globs: vec!["*.tmp".into(), "node_modules/**".into(), "Thumbs.db".into()],
            ignore_temp_lock_files: true,
        })
        .unwrap();

        assert!(!filter.allows(".synvero-target"));
        assert!(!filter.allows("a/.synvero.tmp.123"));
        assert!(!filter.allows("sub/Thumbs.db"));
        assert!(!filter.allows("draft.tmp"));
        assert!(!filter.allows("node_modules/pkg/index.js"));
        assert!(!filter.allows("finanzen/.~lock.Schuldenschein.xlsx#"));
        assert!(!filter.allows("docs/~$Bericht.docx"));
        assert!(!filter.allows("downloads/video.mp4.crdownload"));
        assert!(filter.allows("finanzen/Schuldenschein.xlsx"));
        assert!(filter.allows("docs/readme.md"));
        assert!(filter.allows("docs/part1.pdf"));
    }

    #[test]
    fn include_globs_restrict_matches() {
        let filter = PathFilter::from_config(&FilterConfig {
            include_globs: vec!["*.pdf".into(), "photos/**".into()],
            exclude_globs: vec!["photos/private/**".into()],
            ignore_temp_lock_files: true,
        })
        .unwrap();

        assert!(filter.allows("reports/2026.pdf"));
        assert!(filter.allows("photos/vacation/01.jpg"));
        assert!(!filter.allows("photos/private/secret.jpg"));
        assert!(!filter.allows("notes/todo.txt"));
    }

    #[test]
    fn negation_exceptions_override_excludes_and_ignore_files() {
        let filter = PathFilter::from_config_with_ignore_lines(
            &FilterConfig {
                include_globs: vec![],
                exclude_globs: vec!["*.log".into(), "!important.log".into()],
                ignore_temp_lock_files: true,
            },
            &[
                "# comment line".into(),
                "build/**".into(),
                "!build/release.bin".into(),
            ],
        )
        .unwrap();

        assert!(!filter.allows("debug.log"));
        assert!(filter.allows("important.log"));
        assert!(!filter.allows("build/temp.o"));
        assert!(filter.allows("build/release.bin"));
    }
}

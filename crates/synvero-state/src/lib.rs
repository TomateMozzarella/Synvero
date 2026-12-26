pub mod autostart;
pub mod config;
pub mod db;
pub mod diagnostics;
pub mod paths;
pub mod secrets;

pub use autostart::{sync_autostart, sync_autostart_with_daemon, AutostartError};
pub use config::{AppConfig, ConfigError, ConfigStore};
pub use db::{DbError, StateDb};
pub use diagnostics::{collect_diagnostics, init_logging_and_crash_hook, LoggingGuard};
pub use paths::{AppPaths, PathsError, PORTABLE_MARKER_FILE};
pub use secrets::{get_secret, set_secret, SecretError};

use clap::{Parser, Subcommand};
use synvero_engine::SynveroService;

#[derive(Parser)]
#[command(name = "synvero-cli", version, about = "Synvero file synchronization CLI")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print application mode (portable/installed) and data paths
    Info,
    /// List configured jobs and live target probe status
    List,
    /// Initialize a .synvero-target identity marker in a target directory
    InitTarget {
        path: String,
        #[arg(long)]
        id: Option<String>,
    },
    /// Run a dry-run preview plan for a job
    Preview { job_id: String },
    /// Execute a sync job
    Run {
        job_id: String,
        #[arg(long)]
        allow_guarded_deletions: bool,
    },
    /// Show recent sync history
    History {
        #[arg(long)]
        job: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Export current configuration as TOML to stdout
    ExportConfig,
    /// Validate and import a TOML configuration file
    ImportConfig { path: String },
}

fn main() {
    let cli = Cli::parse();
    let svc = match SynveroService::open_default() {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    };

    let mut exit_code: i32 = 0;
    let res = match cli.command {
        Command::Info => serde_json::to_string_pretty(&svc.app_info()).map_err(|e| e.to_string()),
        Command::List => svc
            .list_job_overviews()
            .map_err(|e| e.to_string())
            .and_then(|v| serde_json::to_string_pretty(&v).map_err(|e| e.to_string())),
        Command::InitTarget { path, id } => svc
            .init_target_marker(&path, id.as_deref())
            .map_err(|e| e.to_string())
            .and_then(|v| serde_json::to_string_pretty(&v).map_err(|e| e.to_string())),
        Command::Preview { job_id } => svc
            .preview_job(&job_id)
            .map_err(|e| e.to_string())
            .and_then(|v| serde_json::to_string_pretty(&v).map_err(|e| e.to_string())),
        Command::Run {
            job_id,
            allow_guarded_deletions,
        } => svc
            .execute_job(&job_id, allow_guarded_deletions)
            .map_err(|e| e.to_string())
            .and_then(|v| {
                // P1-18: Never exit 0 when a sync was cancelled or had partial failures.
                exit_code = match v.run.status {
                    synvero_core::RunStatus::Succeeded if v.errors.is_empty() => 0,
                    synvero_core::RunStatus::Cancelled => 130,
                    synvero_core::RunStatus::PartialFailure => 2,
                    _ => 1,
                };
                serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
            }),
        Command::History { job, limit } => svc
            .list_runs(job.as_deref(), limit)
            .map_err(|e| e.to_string())
            .and_then(|v| serde_json::to_string_pretty(&v).map_err(|e| e.to_string())),
        Command::ExportConfig => svc.export_config_toml().map_err(|e| e.to_string()),
        Command::ImportConfig { path } => std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|raw| svc.import_config_toml(&raw).map_err(|e| e.to_string()))
            .map(|count| format!("{{\"imported_jobs\": {count}}}")),
    };

    match res {
        Ok(output) => {
            println!("{output}");
            if exit_code != 0 {
                std::process::exit(exit_code);
            }
        }
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    }
}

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
            .and_then(|v| serde_json::to_string_pretty(&v).map_err(|e| e.to_string())),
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
        Ok(output) => println!("{output}"),
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    }
}

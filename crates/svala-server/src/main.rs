use svala_server::{api, db, plan, report, scan, stream, subs};

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(name = "svala", version, about = "Svala media server (spike)")]
struct Cli {
    /// SQLite database file.
    #[arg(long, global = true, default_value = "svala.db")]
    db: PathBuf,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Scan library folders (incremental: unchanged files are skipped).
    Scan {
        /// TV library roots (one folder per show).
        #[arg(long)]
        tv: Vec<PathBuf>,
        /// Movie library roots.
        #[arg(long)]
        movies: Vec<PathBuf>,
        /// Concurrent ffprobe processes.
        #[arg(long, default_value_t = 4)]
        concurrency: usize,
    },
    /// Run the HTTP server.
    Serve {
        #[arg(long, default_value = "0.0.0.0:8580")]
        listen: SocketAddr,
        /// Max concurrent full (video) transcodes, until changed in the admin settings.
        #[arg(long, default_value_t = 2)]
        max_transcodes: usize,
        /// Max concurrent remux / audio-only sessions, until changed in the admin settings.
        #[arg(long, default_value_t = 8)]
        max_remux: usize,
        /// Where extracted subtitles etc. are cached.
        #[arg(long, default_value = "cache")]
        cache_dir: PathBuf,
        /// Where daily copies of the database go (the last 7 are kept).
        #[arg(long, default_value = "backups")]
        backup_dir: PathBuf,
        /// Where the Android apps to hand out are (phone.apk + phone.json, tv.apk + tv.json).
        #[arg(long, default_value = "apps")]
        apps_dir: PathBuf,
    },
    /// Print the OpenAPI description of the HTTP API (committed as docs/openapi.json).
    Openapi,
    /// Dry-run: how would a client profile (chrome, android-tv) play the library?
    Report {
        #[arg(default_value = "chrome")]
        profile: String,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    use tracing_subscriber::prelude::*;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,sqlx=warn".into());
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_filter(filter))
        // Recent warnings/errors for the admin dashboard, whatever RUST_LOG says.
        .with(
            svala_server::logs::CaptureLayer
                .with_filter(tracing_subscriber::filter::LevelFilter::WARN),
        )
        .init();
    let cli = Cli::parse();
    if let Cmd::Openapi = cli.cmd {
        print!("{}", api::openapi_pretty());
        return Ok(());
    }
    let pool = db::open(&cli.db).await?;

    match cli.cmd {
        Cmd::Scan {
            tv,
            movies,
            concurrency,
        } => {
            let roots = tv
                .into_iter()
                .map(|p| (p, scan::LibKind::Tv))
                .chain(movies.into_iter().map(|p| (p, scan::LibKind::Movies)));
            for (root, kind) in roots {
                let t = std::time::Instant::now();
                let s = scan::scan(&pool, &root, kind, concurrency)
                    .await
                    .with_context(|| format!("scanning {}", root.display()))?;
                println!(
                    "{}: {} files, {} unchanged, {} probed ({} errors), {} removed in {:.1?}",
                    root.display(),
                    s.files,
                    s.unchanged,
                    s.probed,
                    s.errors,
                    s.removed,
                    t.elapsed()
                );
            }
        }
        Cmd::Serve {
            listen,
            max_transcodes,
            max_remux,
            cache_dir,
            backup_dir,
            apps_dir,
        } => {
            tokio::spawn(svala_server::backup::run(pool.clone(), backup_dir.clone()));
            let limits = stream::Limits::new(max_transcodes, max_remux);
            limits.load_settings(&pool).await?;
            let subs = std::sync::Arc::new(subs::SubStore::new(cache_dir.join("subs")));
            let enabled = db::get_setting::<bool>(&pool, subs::SETTING_BACKGROUND)
                .await?
                .unwrap_or(true);
            subs.set_background_enabled(enabled);
            tokio::spawn(subs::run_worker(subs.clone(), pool.clone(), limits.clone()));
            let jobs = svala_server::jobs::JobRunner::start_with(
                pool.clone(),
                svala_server::identify::Config {
                    artwork_dir: Some(svala_server::identify::artwork_dir(&cache_dir)),
                    ..Default::default()
                },
            )
            .await?;
            tokio::spawn(svala_server::jobs::run_scheduler(
                jobs.clone(),
                pool.clone(),
            ));
            let state = api::AppState::new(pool.clone(), limits.clone(), subs, jobs).with_paths(
                api::ServerPaths {
                    db: Some(cli.db.clone()),
                    cache_dir: Some(cache_dir.clone()),
                    backup_dir: Some(backup_dir),
                    apps_dir: Some(apps_dir),
                },
            );
            tokio::spawn(svala_server::artwork::run_warmer(
                state.images.clone(),
                pool,
                limits,
            ));
            let app = api::router(state).layer(tower_http::trace::TraceLayer::new_for_http());
            let listener = tokio::net::TcpListener::bind(listen).await?;
            tracing::info!(%listen, "listening");
            axum::serve(listener, app).await?;
        }
        Cmd::Openapi => unreachable!(),
        Cmd::Report { profile } => {
            let caps = plan::builtin_profile(&profile)
                .with_context(|| format!("unknown profile {profile} (try chrome, android-tv)"))?;
            report::build(&pool, &caps).await?.print();
        }
    }
    Ok(())
}

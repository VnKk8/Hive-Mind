use clap::{Parser, Subcommand};
use hive_server::{
    api::{App, router},
    config::Config,
    engine::{Hive, LAST_LOOK},
    llm,
    people::People,
    search,
};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
    time::{Duration, Instant},
};
use tracing::{info, warn};

/// Hive brings AI agents of different people together while they work.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Settings file. Without it Hive reads hive.toml if there is one.
    #[arg(short, long, global = true, env = "HIVE_CONFIG")]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start the server.
    Serve,
    /// Create the first team and yourself as admin. Shows your token once.
    Init {
        #[arg(long)]
        name: String,
        #[arg(long)]
        team: String,
    },
    /// Ask the search model a small example question.
    CheckLlm,
    /// Make a new token for somebody, for example if the only admin has lost theirs.
    ResetToken { name: String },
    /// Ask a running server whether it is well. For containers.
    Health,
}

fn main() -> ExitCode {
    // Must be there before the first connection. It only fails if there is one already.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    match tokio::runtime::Runtime::new().expect("runtime").block_on(run(Args::parse())) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: Args) -> Result<(), String> {
    let standard = Path::new("hive.toml");
    let config = Config::load(args.config.as_deref().or_else(|| standard.exists().then_some(standard)))?;
    let data = config.server.data.clone();
    match args.command {
        Command::Serve => serve(config).await,
        Command::Init { name, team } => {
            let _alone = alone(&data)?;
            let mut people = open(&data)?;
            if !people.is_empty() {
                return Err("There are people already. Add more on the dashboard under People.".into());
            }
            if !people.teams().iter().any(|t| t.name == team.trim()) {
                people.add_team(&team)?
            }
            let token = people.add_person(&name, &team, true)?;
            println!("Your personal token. It is shown only now, so keep it somewhere safe:\n\n{token}\n\nStart the server with: hive serve");
            Ok(())
        }
        Command::CheckLlm => {
            let llm = stored(&config.llm, &data, "llm.json")?.ok_or("No search model is set. Set one in hive.toml or on the dashboard.")?;
            println!("Asking {} at {} ...", llm.model, llm.endpoint());
            let started = Instant::now();
            search::trial(&llm::Client::new(Some(llm))).await?;
            println!("It found the right colleague in the example, in {:.1} seconds.", started.elapsed().as_secs_f32());
            Ok(())
        }
        Command::ResetToken { name } => {
            let _alone = alone(&data)?;
            println!("The new token of {name}. It is shown only now:\n\n{}", open(&data)?.reset_token(&name)?);
            Ok(())
        }
        Command::Health => {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            // A server with its own certificate would need its name here, so only the port counts then.
            let mut to = config.server.listen;
            if to.ip().is_unspecified() {
                to.set_ip(std::net::Ipv4Addr::LOCALHOST.into())
            }
            let ask = async {
                let mut s = tokio::net::TcpStream::connect(to).await?;
                if config.server.tls_cert.is_some() {
                    return Ok(true);
                }
                s.write_all(b"GET /healthz HTTP/1.1\r\nHost: hive\r\nConnection: close\r\n\r\n").await?;
                let mut answer = String::new();
                s.read_to_string(&mut answer).await?;
                Ok::<_, std::io::Error>(answer.starts_with("HTTP/1.1 200"))
            };
            match tokio::time::timeout(Duration::from_secs(3), ask).await {
                Ok(Ok(true)) => Ok(()),
                _ => Err(format!("Hive does not answer at {to}.")),
            }
        }
    }
}

fn open(data: &Path) -> Result<People, String> {
    People::open(data).map_err(|e| format!("Cannot read {}: {e}", data.display()))
}

/// Two programs that write the same files would undo each other's changes.
fn alone(data: &Path) -> Result<File, String> {
    let e = |e: &dyn std::fmt::Display| format!("Cannot write to {}: {e}", data.display());
    fs::create_dir_all(data).map_err(|x| e(&x))?;
    let file = File::create(data.join("lock")).map_err(|x| e(&x))?;
    file.try_lock().map_err(|_| "Hive is already running with this data folder. Stop it first.".to_string())?;
    Ok(file)
}

/// The configuration wins over what was entered on the dashboard.
fn stored<T: Clone + serde::de::DeserializeOwned>(set: &Option<T>, data: &Path, name: &str) -> Result<Option<T>, String> {
    if set.is_some() {
        return Ok(set.clone());
    }
    let file = data.join(name);
    match fs::read(&file) {
        Ok(b) => serde_json::from_slice(&b).map(Some).map_err(|e| format!("{} is damaged: {e}", file.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Cannot read {}: {e}", file.display())),
    }
}

async fn serve(config: Config) -> Result<(), String> {
    config.check_listen()?;
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_env("HIVE_LOG").unwrap_or_else(|_| "info".into())).init();
    let _alone = alone(&config.server.data)?;
    let people = open(&config.server.data)?;
    if people.is_empty() {
        return Err("Nobody can sign in yet. Create yourself first: hive init --name \"Your name\" --team \"Your team\"".into());
    }
    let llm = stored(&config.llm, &config.server.data, "llm.json")?;
    let knowledge = stored(&config.knowledge, &config.server.data, "knowledge.json")?;
    match &llm {
        Some(l) => info!("search model {} at {}", l.model, l.endpoint()),
        None => warn!("no search model yet, so nobody can be brought together. Set one on the dashboard under Search model"),
    }
    if let Some(k) = &knowledge {
        info!("knowledge base at {}", k.address())
    }
    let s = &config.server;
    let https = s.tls_cert.is_some() || s.behind_proxy;
    let client = Arc::new(llm::Client::new(llm));
    let hive = Hive::new(people, client.clone(), Duration::from_secs(s.keep_profiles_hours * 3600), LAST_LOOK);
    hive.connect_knowledge(knowledge);
    let app = App::new(hive.clone(), client, config.llm.is_some(), config.knowledge.is_some(), s.data.clone(), https);
    tokio::spawn(async move {
        let mut every = tokio::time::interval(Duration::from_secs(15));
        loop {
            every.tick().await;
            hive.with(|s| s.tidy(Instant::now()));
            tokio::spawn(hive.clone().keep());
            tokio::spawn(hive.clone().catch_up());
        }
    });
    let handle = axum_server::Handle::new();
    let stop = handle.clone();
    tokio::spawn(async move {
        stop_signal().await;
        info!("stopping");
        stop.graceful_shutdown(Some(Duration::from_secs(2)))
    });
    let service = router(app).into_make_service();
    let failed = |e: std::io::Error| format!("Cannot listen on {}: {e}", s.listen);
    let page = format!("{}://{}", if s.tls_cert.is_some() { "https" } else { "http" }, s.listen);
    info!("Hive {} is ready, dashboard at {page}", env!("CARGO_PKG_VERSION"));
    match (&s.tls_cert, &s.tls_key) {
        (Some(cert), Some(key)) => {
            let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key).await.map_err(|e| format!("Cannot use the certificate: {e}"))?;
            axum_server::bind_rustls(s.listen, tls).handle(handle).serve(service).await.map_err(failed)
        }
        _ => axum_server::bind(s.listen).handle(handle).serve(service).await.map_err(failed),
    }
}

async fn stop_signal() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal");
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

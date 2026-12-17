mod cli;
mod tui;
mod ui;

use clap::Parser;

fn main() -> anyhow::Result<()> {
    let cli = cli::Cli::parse();
    if !matches!(cli.command, cli::Command::Tui { .. }) {
        tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                    "info,iroh=warn,noq=warn,noq_proto=error,swarm_discovery=warn".into()
                }),
            )
            .with_writer(std::io::stderr)
            .init();
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let json = cli.json;
    let profile = cli.profile;
    // UI/TUI keep their own signatures: resolve profile paths here.
    let profile_paths = |config: Option<std::path::PathBuf>,
                         control_sock: Option<std::path::PathBuf>|
     -> anyhow::Result<_> {
        let Some(p) = profile.as_deref() else {
            return Ok((config, control_sock));
        };
        let config = match config {
            Some(c) => c,
            None => p2p_vpn::config::profile_config_path(p)?,
        };
        let control_sock = match control_sock {
            Some(s) => s,
            None => p2p_vpn::config::profile_client_socket_path(p)?,
        };
        Ok((Some(config), Some(control_sock)))
    };
    match cli.command {
        cli::Command::Ui {
            config,
            control_sock,
            minimized,
            uri,
        } => {
            // The desktop worker re-resolves named sockets as daemons start.
            let (config, control_sock) = match (&profile, config) {
                (Some(name), None) => (Some(p2p_vpn::config::profile_config_path(name)?), control_sock),
                (_, config) => profile_paths(config, control_sock)?,
            };
            ui::run(rt.handle().clone(), config, control_sock, minimized, uri)
        }
        cli::Command::Tui {
            config,
            control_sock,
        } => {
            let (config, control_sock) = profile_paths(config, control_sock)?;
            tui::run(rt.handle().clone(), config, control_sock)
        }
        other => rt.block_on(cli::run(cli::Cli {
            command: other,
            json,
            profile,
        })),
    }
}

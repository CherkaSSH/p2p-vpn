//! Background IPC worker polling the daemon.

use super::*;

pub(super) struct WorkerTarget {
    pub(super) explicit: Option<PathBuf>,
    pub(super) profile: Option<String>,
}

impl WorkerTarget {
    pub(super) fn socket(&self) -> PathBuf {
        if let Some(sock) = &self.explicit {
            return sock.clone();
        }
        match &self.profile {
            Some(name) => p2p_vpn::config::profile_client_socket_path(name)
                .expect("validated profile name"),
            None => client_control_socket_path(),
        }
    }

    fn service_status(&self) -> ServiceStatus {
        let mut st = service::probe_status();
        if let Some(name) = &self.profile {
            st.systemd_available &= cfg!(target_os = "linux");
            st.installed = st.systemd_available;
            st.enabled = false;
            st.active = false;
            #[cfg(target_os = "linux")]
            if st.installed {
                st.active = service::ProfileCommand::active(name);
            }
            #[cfg(not(target_os = "linux"))]
            let _ = name;
        }
        st
    }
}

pub(super) fn spawn_worker(
    rt: &tokio::runtime::Handle,
    ctx: egui::Context,
    target: WorkerTarget,
    cancel: CancellationToken,
) -> (tokio_mpsc::UnboundedSender<WorkerCmd>, std_mpsc::Receiver<WorkerEvent>) {
    let (tx_cmd, mut rx_cmd) = tokio_mpsc::unbounded_channel();
    let (tx_ev, rx_ev) = std_mpsc::channel();
    let target = Arc::new(target);
    rt.spawn(async move {
        let mut ticker = tokio::time::interval(POLL_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = ticker.tick() => {
                    let ev = poll_status(Some(&target.socket())).await;
                    if tx_ev.send(ev).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
                cmd = rx_cmd.recv() => {
                    let Some(cmd) = cmd else { break };
                    match cmd {
                        WorkerCmd::RefreshStatus => {
                            ticker.reset_immediately();
                        }
                        WorkerCmd::FetchInvite { config_path, generation } => {
                            let ev = WorkerEvent::Invite {
                                generation,
                                result: fetch_invite(Some(&target.socket()), &config_path).await,
                            };
                            if tx_ev.send(ev).is_err() {
                                break;
                            }
                            ctx.request_repaint();
                        }
                        WorkerCmd::RefreshService => {
                            let tx = tx_ev.clone();
                            let ctx = ctx.clone();
                            let target = target.clone();
                            tokio::spawn(async move {
                                let st = tokio::task::spawn_blocking(move || target.service_status())
                                    .await
                                    .unwrap_or_default();
                                let _ = tx.send(WorkerEvent::ServiceStatus(st));
                                ctx.request_repaint();
                            });
                        }
                        WorkerCmd::RunServiceAction {
                            action,
                            config_path,
                            sock,
                            elevation,
                        } => {
                            let tx = tx_ev.clone();
                            let ctx = ctx.clone();
                            let target = target.clone();
                            tokio::spawn(async move {
                                let control = target.clone();
                                let res = tokio::task::spawn_blocking(move || {
                                    #[cfg(target_os = "linux")]
                                    if let Some(name) = &control.profile {
                                        service::ProfileCommand::new(name, action, &config_path, &sock)
                                            .map_err(|e| service::ElevationError::Failed(e.to_string()))?
                                            .run(elevation)?;
                                        return Ok(control.service_status());
                                    }
                                    service::run_service_action_with(
                                        action,
                                        &config_path,
                                        &sock,
                                        elevation,
                                    )?;
                                    if matches!(action, ServiceAction::Install) {
                                        let _ = service::ensure_desktop_integration();
                                    }
                                    Ok::<_, service::ElevationError>(control.service_status())
                                })
                                .await
                                .map_err(|e| service::ElevationError::Failed(e.to_string()))
                                .and_then(|r| r);
                                let _ = tx.send(WorkerEvent::ServiceActionDone {
                                    action,
                                    result: res,
                                });
                                // Immediately poll daemon status after a start/stop/install/restart.
                                let ev = poll_status(Some(&target.socket())).await;
                                let _ = tx.send(ev);
                                ctx.request_repaint();
                            });
                        }
                        WorkerCmd::SendSecurityIpc { req, toast } => {
                            let tx = tx_ev.clone();
                            let ctx = ctx.clone();
                            let sock = target.socket();
                            tokio::spawn(async move {
                                let result = match request(&sock, &req).await {
                                    Ok(IpcResponse::Ok { status }) => Ok(status),
                                    Ok(IpcResponse::Error { message }) => Err(message),
                                    Ok(_) => Err("unexpected daemon response".into()),
                                    Err(e) => Err(e.to_string()),
                                };
                                let _ = tx.send(WorkerEvent::SecurityIpcDone { toast, result });
                                ctx.request_repaint();
                            });
                        }
                        WorkerCmd::FetchHubToken => {
                            let tx = tx_ev.clone();
                            let ctx = ctx.clone();
                            let sock = target.socket();
                            tokio::spawn(async move {
                                let res = match request(&sock, &IpcRequest::HubToken).await {
                                    Ok(IpcResponse::HubToken { token }) => Ok(token),
                                    Ok(IpcResponse::Error { message }) => Err(message),
                                    Ok(_) => Err("unexpected daemon response".into()),
                                    Err(e) => Err(e.to_string()),
                                };
                                let _ = tx.send(WorkerEvent::HubToken(res));
                                ctx.request_repaint();
                            });
                        }
                        WorkerCmd::CheckUpdate => {
                            let tx = tx_ev.clone();
                            let ctx = ctx.clone();
                            tokio::spawn(async move {
                                let res = p2p_vpn::update::check_for_update()
                                    .await
                                    .map_err(|e| format!("{e:#}"));
                                let _ = tx.send(WorkerEvent::UpdateChecked(res));
                                ctx.request_repaint();
                            });
                        }
                    }
                }
            }
        }
    });
    (tx_cmd, rx_ev)
}

pub(crate) fn resolve_sock(explicit: Option<&Path>) -> PathBuf {
    explicit
        .map(Path::to_path_buf)
        .unwrap_or_else(client_control_socket_path)
}

pub(crate) fn sock_exists(sock: &Path) -> bool {
    if cfg!(unix) { sock.exists() } else { true }
}

pub(crate) async fn poll_status(explicit_sock: Option<&Path>) -> WorkerEvent {
    let sock = resolve_sock(explicit_sock);
    if !sock_exists(&sock) {
        return WorkerEvent::Offline {
            sock,
            error: "daemon socket not found".into(),
        };
    }
    match request(&sock, &IpcRequest::Status).await {
        Ok(IpcResponse::Status(status)) => WorkerEvent::Status {
            sock,
            status,
            at: Instant::now(),
        },
        Ok(IpcResponse::Error { message }) => WorkerEvent::Offline {
            sock,
            error: format!("daemon error: {message}"),
        },
        Ok(_) => WorkerEvent::Offline {
            sock,
            error: "unexpected daemon response".into(),
        },
        Err(e) => WorkerEvent::Offline {
            sock,
            error: e.to_string(),
        },
    }
}

pub(crate) async fn fetch_invite(
    explicit_sock: Option<&Path>,
    config_path: &Path,
) -> std::result::Result<InviteResult, String> {
    let sock = resolve_sock(explicit_sock);
    if sock_exists(&sock)
        && let Ok(IpcResponse::Invite { token }) = request(&sock, &IpcRequest::Invite).await
    {
        let payload = InvitePayload::decode(&token).map_err(|e| e.to_string())?;
        return Ok(InviteResult {
            token,
            payload,
            live: true,
        });
    }
    let cfg = Config::load(config_path).map_err(|e| e.to_string())?;
    let persisted = PeerStateStore::for_config(config_path).load();
    let payload = offline_invite(&cfg, &persisted).map_err(|e| e.to_string())?;
    let token = payload.encode().map_err(|e| e.to_string())?;
    Ok(InviteResult {
        token,
        payload,
        live: false,
    })
}

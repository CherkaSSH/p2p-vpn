//! JNI entry points. Android owns the service lifecycle; the engine owns its
//! duplicate of the TUN descriptor and all transport tasks until shutdown.
use std::{
    os::fd::BorrowedFd,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    ptr,
    sync::{Mutex, OnceLock},
};

use anyhow::{Context, Result, ensure};
use jni::{
    JNIEnv,
    objects::{GlobalRef, JClass, JObject, JString},
    sys::{jboolean, jint, jstring},
};
use serde_json::json;
use tokio::runtime::{Builder, Runtime};

use super::{
    AccessAction, InvitePayload, Profile, inspect_hub_token, load, offline_invite_for_path,
    profile_summary_json, remove_static_peer_if_present, update_firewall, update_offline_access,
    update_require_approval, update_topology,
};
use crate::{
    config::{PeerStateStore, TopologyConfig, parse_endpoint_id},
    firewall::FirewallConfig,
    mesh::{MeshHandle, MeshNode, MeshRuntimeOpts},
    tun::RealTun,
};

struct Session {
    config_path: PathBuf,
    mesh: MeshHandle,
    runtime: Runtime,
}

static APPLICATION: OnceLock<GlobalRef> = OnceLock::new();
static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn session() -> std::sync::MutexGuard<'static, Option<Session>> {
    SESSION.lock().unwrap_or_else(|e| e.into_inner())
}

// JNI must never unwind into ART. Never expose error chains (they may include TOML or invites).
fn call<T: Default>(mut env: JNIEnv<'_>, f: impl FnOnce(&mut JNIEnv<'_>) -> Result<T>) -> T {
    match catch_unwind(AssertUnwindSafe(|| f(&mut env))) {
        Ok(Ok(value)) => return value,
        Ok(Err(err)) => {
            let _ = env.throw_new("java/lang/IllegalArgumentException", err.to_string());
        }
        Err(_) => {
            let _ = env.throw_new("java/lang/IllegalArgumentException", "VPN engine failed.");
        }
    }
    T::default()
}

fn config_path(env: &mut JNIEnv<'_>, dir: &JString<'_>) -> Result<PathBuf> {
    let path: String = env.get_string(dir)?.into();
    Ok(PathBuf::from(path).join("config.toml"))
}

fn summary_string(env: &JNIEnv<'_>, path: &std::path::Path, cfg: &crate::config::Config) -> Result<jstring> {
    let info = profile_summary_json(path, cfg)?;
    Ok(env.new_string(info.to_string())?.into_raw())
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_initialize(
    env: JNIEnv,
    _: JClass,
    app: JObject,
) {
    call(env, |env| {
        let vm = env.get_java_vm()?;
        let context = env.new_global_ref(app)?;
        APPLICATION.get_or_init(|| {
            // SAFETY: this process-wide JVM and application global reference live for the
            // process lifetime. OnceLock publishes the context before any endpoint starts.
            unsafe {
                iroh::dns::install_android_jni_context(
                    vm.get_java_vm_pointer().cast(),
                    context.as_obj().as_raw().cast(),
                );
            }
            context
        });
        Ok(())
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_readInvite(
    env: JNIEnv,
    _: JClass,
    token: JString,
) -> jstring {
    call(env, |env| {
        let token: String = env.get_string(&token)?.into();
        let invite = InvitePayload::decode(&token).context("Invalid invite.")?;
        let info = json!({"name": invite.network_name, "subnet": invite.subnet()?,
            "peers": invite.bootstrap_peers.len(), "hub": invite.hub_mode});
        Ok(env.new_string(info.to_string())?.into_raw())
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_writeProfile(
    env: JNIEnv,
    _: JClass,
    dir: JString,
    settings: JString,
    token: JString,
) -> jstring {
    call(env, |env| {
        let path = config_path(env, &dir)?;
        let data: String = env.get_string(&settings)?.into();
        let profile: Profile = serde_json::from_str(&data).context("Invalid network settings.")?;
        let token: String = env.get_string(&token)?.into();
        let existing = path.try_exists()?.then(|| load(&path)).transpose()?;
        let config = profile.configure(existing, &token)?;
        config.save(&path).context("Could not save this profile.")?;
        summary_string(env, &path, &config)
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_readProfile(
    env: JNIEnv,
    _: JClass,
    dir: JString,
) -> jstring {
    call(env, |env| {
        let path = config_path(env, &dir)?;
        let cfg = load(&path)?;
        summary_string(env, &path, &cfg)
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_startVpn(
    env: JNIEnv,
    _: JClass,
    dir: JString,
    fd: jint,
) {
    call(env, |env| {
        let mut current = session();
        ensure!(current.is_none(), "Disconnect the current VPN first.");
        let path = config_path(env, &dir)?;
        let cfg = load(&path)?;
        let state = PeerStateStore::for_config(&path).path().to_path_buf();
        ensure!(fd >= 0, "VPN interface unavailable.");
        // SAFETY: the service holds its ParcelFileDescriptor open across this call.
        let owned = unsafe { BorrowedFd::borrow_raw(fd) }.try_clone_to_owned()?;
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        // Poll the startup future on a runtime worker, not the smaller Android Java stack.
        let mesh = runtime
            .block_on(runtime.spawn(async move {
                let (rx, tx, tun) = RealTun::from_vpn_service(owned, cfg.interface.mtu)?;
                MeshNode::start(
                    cfg,
                    Some(state),
                    rx,
                    tx,
                    MeshRuntimeOpts {
                        tun: Some(tun),
                        ..Default::default()
                    },
                )
                .await
            }))
            .context("VPN startup failed.")??;
        *current = Some(Session {
            config_path: path,
            mesh,
            runtime,
        });
        Ok(())
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_readStatus(env: JNIEnv, _: JClass) -> jstring {
    call(env, |env| {
        let current = session();
        let Some(active) = current.as_ref() else {
            return Ok(ptr::null_mut());
        };
        ensure!(!active.mesh.endpoint().is_closed(), "VPN endpoint closed.");
        let status = serde_json::to_string(&active.mesh.status())?;
        Ok(env.new_string(status)?.into_raw())
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_invite(env: JNIEnv, _: JClass) -> jstring {
    call(env, |env| {
        let current = session();
        let active = current
            .as_ref()
            .context("Connect before sharing an invite.")?;
        Ok(env.new_string(active.mesh.build_invite()?)?.into_raw())
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_offlineInvite(
    env: JNIEnv,
    _: JClass,
    dir: JString,
) -> jstring {
    call(env, |env| {
        let path = config_path(env, &dir)?;
        let current = session();
        let token = if let Some(active) = current.as_ref().filter(|s| s.config_path == path) {
            active.mesh.build_invite()?
        } else {
            drop(current);
            offline_invite_for_path(&path)?
        };
        Ok(env.new_string(token)?.into_raw())
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_approvePeer(
    env: JNIEnv,
    _: JClass,
    dir: JString,
    endpoint_id: JString,
) {
    call(env, |env| {
        let path = config_path(env, &dir)?;
        let raw_id: String = env.get_string(&endpoint_id)?.into();
        let id = parse_endpoint_id(&raw_id).map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let current = session();
        if let Some(active) = current.as_ref().filter(|s| s.config_path == path) {
            active
                .mesh
                .approve_peer(id)
                .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        } else {
            drop(current);
            update_offline_access(&path, &id.to_string(), AccessAction::Approve)?;
        }
        Ok(())
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_denyPeer(
    env: JNIEnv,
    _: JClass,
    dir: JString,
    endpoint_id: JString,
) {
    call(env, |env| {
        let path = config_path(env, &dir)?;
        let raw_id: String = env.get_string(&endpoint_id)?.into();
        let id = parse_endpoint_id(&raw_id).map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let current = session();
        if let Some(active) = current.as_ref().filter(|s| s.config_path == path) {
            active
                .mesh
                .deny_peer(id)
                .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        } else {
            drop(current);
            update_offline_access(&path, &id.to_string(), AccessAction::Deny)?;
        }
        Ok(())
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_revokePeer(
    env: JNIEnv,
    _: JClass,
    dir: JString,
    endpoint_id: JString,
) {
    call(env, |env| {
        let path = config_path(env, &dir)?;
        let raw_id: String = env.get_string(&endpoint_id)?.into();
        let id = parse_endpoint_id(&raw_id).map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let current = session();
        if let Some(active) = current.as_ref().filter(|s| s.config_path == path) {
            active
                .mesh
                .revoke_peer(id)
                .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        } else {
            drop(current);
            update_offline_access(&path, &id.to_string(), AccessAction::Revoke)?;
        }
        Ok(())
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_removePeer(
    env: JNIEnv,
    _: JClass,
    dir: JString,
    endpoint_id: JString,
) {
    call(env, |env| {
        let path = config_path(env, &dir)?;
        let raw_id: String = env.get_string(&endpoint_id)?.into();
        let id = parse_endpoint_id(&raw_id).map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let canonical = id.to_string();
        remove_static_peer_if_present(&path, &canonical)?;
        let current = session();
        if let Some(active) = current.as_ref().filter(|s| s.config_path == path) {
            active
                .mesh
                .deny_peer(id)
                .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        } else {
            drop(current);
            update_offline_access(&path, &canonical, AccessAction::Deny)?;
        }
        Ok(())
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_setRequireApproval(
    env: JNIEnv,
    _: JClass,
    dir: JString,
    require: jboolean,
) {
    call(env, |env| {
        let path = config_path(env, &dir)?;
        let enabled = require != 0;
        update_require_approval(&path, enabled)?;
        let current = session();
        if let Some(active) = current.as_ref().filter(|s| s.config_path == path) {
            active
                .mesh
                .set_require_approval(enabled)
                .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        }
        Ok(())
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_setFirewall(
    env: JNIEnv,
    _: JClass,
    dir: JString,
    firewall_json: JString,
) -> jstring {
    call(env, |env| {
        let path = config_path(env, &dir)?;
        let raw: String = env.get_string(&firewall_json)?.into();
        let fw: FirewallConfig =
            serde_json::from_str(&raw).context("Invalid firewall configuration.")?;
        let normalized = update_firewall(&path, fw)?;
        let current = session();
        if let Some(active) = current.as_ref().filter(|s| s.config_path == path) {
            active
                .mesh
                .set_firewall(normalized.clone())
                .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        }
        Ok(env
            .new_string(serde_json::to_string(&normalized)?)?
            .into_raw())
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_saveTopology(
    env: JNIEnv,
    _: JClass,
    dir: JString,
    topology_json: JString,
    lan_discovery: jboolean,
) -> jstring {
    call(env, |env| {
        let path = config_path(env, &dir)?;
        let raw: String = env.get_string(&topology_json)?.into();
        let topology: TopologyConfig =
            serde_json::from_str(&raw).context("Invalid topology configuration.")?;
        let cfg = update_topology(&path, topology, lan_discovery != 0)?;
        summary_string(env, &path, &cfg)
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_hubToken(env: JNIEnv, _: JClass) -> jstring {
    call(env, |env| {
        let current = session();
        let active = current
            .as_ref()
            .context("Connect in hub mode before generating a hub token.")?;
        let token = active
            .mesh
            .hub_token()
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        Ok(env.new_string(token)?.into_raw())
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_readHubToken(
    env: JNIEnv,
    _: JClass,
    token: JString,
) -> jstring {
    call(env, |env| {
        let raw: String = env.get_string(&token)?.into();
        let info = inspect_hub_token(&raw)?;
        Ok(env.new_string(info.to_string())?.into_raw())
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_mergeHub(
    env: JNIEnv,
    _: JClass,
    token: JString,
) {
    call(env, |env| {
        let raw: String = env.get_string(&token)?.into();
        let current = session();
        let active = current
            .as_ref()
            .context("Connect in hub mode before merging hubs.")?;
        active
            .mesh
            .merge_hub(&raw)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        Ok(())
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_acceptMerge(
    env: JNIEnv,
    _: JClass,
    endpoint_id: JString,
) {
    call(env, |env| {
        let raw: String = env.get_string(&endpoint_id)?.into();
        let id = parse_endpoint_id(&raw).map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let current = session();
        let active = current
            .as_ref()
            .context("Connect in hub mode first.")?;
        active
            .mesh
            .accept_merge(id)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        Ok(())
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_denyMerge(
    env: JNIEnv,
    _: JClass,
    endpoint_id: JString,
) {
    call(env, |env| {
        let raw: String = env.get_string(&endpoint_id)?.into();
        let id = parse_endpoint_id(&raw).map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let current = session();
        let active = current
            .as_ref()
            .context("Connect in hub mode first.")?;
        active
            .mesh
            .deny_merge(id)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        Ok(())
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_unmergeHub(
    env: JNIEnv,
    _: JClass,
    endpoint_id: JString,
    force: jboolean,
) {
    call(env, |env| {
        let raw: String = env.get_string(&endpoint_id)?.into();
        let id = parse_endpoint_id(&raw).map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let current = session();
        let active = current
            .as_ref()
            .context("Connect in hub mode first.")?;
        active
            .mesh
            .unmerge_hub(id, force != 0)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        Ok(())
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_networkChanged(env: JNIEnv, _: JClass) {
    call(env, |_| {
        if let Some(active) = session().as_ref() {
            let endpoint = active.mesh.endpoint().clone();
            active
                .runtime
                .spawn(async move { endpoint.network_change().await });
        }
        Ok(())
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_tech_p2pvpn_MeshEngine_stop(env: JNIEnv, _: JClass) {
    call(env, |_| {
        let active = session().take();
        if let Some(active) = active {
            active.runtime.block_on(active.mesh.shutdown());
        }
        Ok(())
    });
}

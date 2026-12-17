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
    sys::{jint, jstring},
};
use serde_json::json;
use tokio::runtime::{Builder, Runtime};

use super::{Config, InvitePayload, Profile, load};
use crate::{
    config::PeerStateStore,
    mesh::{MeshHandle, MeshNode, MeshRuntimeOpts},
    tun::RealTun,
};

struct Session {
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

fn summary(env: &JNIEnv<'_>, cfg: &Config) -> Result<jstring> {
    let info = json!({
        "name": cfg.network.name, "hostname": cfg.network.hostname,
        "subnet": cfg.network.subnet, "ip": cfg.interface.ip, "mtu": cfg.interface.mtu,
    });
    Ok(env.new_string(info.to_string())?.into_raw())
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_p2pvpn_preview_MeshEngine_initialize(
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
extern "system" fn Java_io_p2pvpn_preview_MeshEngine_readInvite(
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
extern "system" fn Java_io_p2pvpn_preview_MeshEngine_writeProfile(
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
        summary(env, &config)
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_p2pvpn_preview_MeshEngine_readProfile(
    env: JNIEnv,
    _: JClass,
    dir: JString,
) -> jstring {
    call(env, |env| {
        let path = config_path(env, &dir)?;
        summary(env, &load(&path)?)
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_p2pvpn_preview_MeshEngine_startVpn(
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
        *current = Some(Session { mesh, runtime });
        Ok(())
    });
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_p2pvpn_preview_MeshEngine_readStatus(env: JNIEnv, _: JClass) -> jstring {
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
extern "system" fn Java_io_p2pvpn_preview_MeshEngine_invite(env: JNIEnv, _: JClass) -> jstring {
    call(env, |env| {
        let current = session();
        let active = current
            .as_ref()
            .context("Connect before sharing an invite.")?;
        Ok(env.new_string(active.mesh.build_invite()?)?.into_raw())
    })
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_p2pvpn_preview_MeshEngine_networkChanged(env: JNIEnv, _: JClass) {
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
extern "system" fn Java_io_p2pvpn_preview_MeshEngine_stop(env: JNIEnv, _: JClass) {
    call(env, |_| {
        let active = session().take();
        if let Some(active) = active {
            active.runtime.block_on(active.mesh.shutdown());
        }
        Ok(())
    });
}

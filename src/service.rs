//! Cross-platform daemon integration (Linux systemd, macOS launchd, *BSD rc.d,
//! Windows SCM/Registry), tray autostart, and `dpvn:` URI scheme registration.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
pub const SYSTEMD_UNIT_NAME: &str = "p2p-vpn.service";
pub const SYSTEMD_UNIT_PATH: &str = "/etc/systemd/system/p2p-vpn.service";
pub const SYSTEMD_RUNTIME_UNIT_PATH: &str = "/run/systemd/system/p2p-vpn.service";
pub const LAUNCHD_DAEMON_LABEL: &str = "io.p2p-vpn.daemon";
pub const LAUNCHD_DAEMON_PLIST_PATH: &str = "/Library/LaunchDaemons/io.p2p-vpn.daemon.plist";
pub const LAUNCHD_AGENT_LABEL: &str = "io.p2p-vpn.ui";
pub const BSD_RC_SERVICE_NAME: &str = "p2p_vpn";
pub const FREEBSD_RC_SCRIPT_PATH: &str = "/usr/local/etc/rc.d/p2p_vpn";
pub const OPENBSD_RC_SCRIPT_PATH: &str = "/etc/rc.d/p2p_vpn";
pub const NETBSD_RC_SCRIPT_PATH: &str = "/etc/rc.d/p2p_vpn";
pub const NETBSD_RC_CONF_PATH: &str = "/etc/rc.conf.d/p2p_vpn";
pub const BSD_PID_PATH: &str = "/var/run/p2p-vpn.pid";
pub const WINDOWS_SERVICE_NAME: &str = "p2p-vpn";
pub const DESKTOP_ENTRY_NAME: &str = "p2p-vpn.desktop";
pub const AUTOSTART_ENTRY_NAME: &str = "p2p-vpn-tray.desktop";
/// Scalable launcher icon installed into the user's hicolor icon theme.
pub const APP_ICON_SVG: &str = include_str!("../assets/p2p-vpn.svg");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceAction {
    Install,
    Uninstall,
    Start,
    Stop,
    Restart,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct ServiceStatus {
    pub systemd_available: bool,
    pub installed: bool,
    pub active: bool,
    pub enabled: bool,
    pub tray_autostart: bool,
    pub uri_handler_installed: bool,
}

/// Quotes an executable or file path for `ExecStart=` / `.desktop` `Exec=` lines.
pub fn quote_exec_arg(p: &Path) -> String {
    let s = p.to_string_lossy();
    if s.is_empty()
        || s.bytes()
            .any(|b| b.is_ascii_whitespace() || matches!(b, b'"' | b'\\' | b'\'' | b'$' | b'`'))
    {
        let escaped = s.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{escaped}\"")
    } else {
        s.into_owned()
    }
}

/// Generates the `/etc/systemd/system/p2p-vpn.service` unit file.
pub fn render_systemd_unit(
    exe: &Path,
    config_path: &Path,
    control_sock: &Path,
    config_uid: u32,
    sock_uid: Option<u32>,
    sock_gid: Option<u32>,
) -> String {
    // A capability-bounded root cannot traverse a desktop user's 0700 home.
    // Run as that user so config reloads and atomic state saves work too.
    let mut identity = String::new();
    let mut caps = "CAP_NET_ADMIN";
    let mut runtime_mode = "0700";
    if let (Some(uid), Some(gid)) = (sock_uid, sock_gid) {
        if uid == config_uid && uid != 0 {
            identity = format!("User={uid}\nGroup={gid}\n");
        } else if uid != 0 || gid != 0 {
            // A root-owned config stays private to root. Only the socket changes hands.
            identity =
                format!("Environment=P2P_VPN_SOCK_UID={uid}\nEnvironment=P2P_VPN_SOCK_GID={gid}\n");
            caps = "CAP_NET_ADMIN CAP_CHOWN";
            runtime_mode = "0711";
        }
    }
    if control_sock.parent() == Some(Path::new("/run/p2p-vpn")) {
        identity.push_str(&format!(
            "RuntimeDirectory=p2p-vpn\nRuntimeDirectoryMode={runtime_mode}\n"
        ));
    }
    format!(
        "[Unit]\n\
         Description=p2p-vpn decentralized L3 mesh VPN\n\
         After=network-online.target\n\
         Wants=network-online.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         {identity}\
         ExecStart={} up --config {} --control-sock {}\n\
         Restart=on-failure\n\
         RestartSec=3\n\
         AmbientCapabilities={caps}\n\
         CapabilityBoundingSet={caps}\n\
         \n\
         [Install]\n\
         WantedBy=multi-user.target\n",
        quote_exec_arg(exe),
        quote_exec_arg(config_path),
        quote_exec_arg(control_sock),
    )
}

/// Generates the user `.desktop` file registering the `dpvn:` URI scheme handler.
pub fn render_desktop_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=p2p-vpn\n\
         Comment=Decentralized peer-to-peer mesh VPN\n\
         Exec={} ui %u\n\
         Icon=p2p-vpn\n\
         Terminal=false\n\
         Categories=Network;Utility;\n\
         MimeType=x-scheme-handler/dpvn;\n",
        quote_exec_arg(exe),
    )
}

/// Generates the XDG autostart `.desktop` entry that starts the UI minimized in the system tray.
pub fn render_autostart_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=p2p-vpn\n\
         Comment=p2p-vpn system tray\n\
         Exec={} ui --minimized\n\
         Icon=p2p-vpn\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n",
        quote_exec_arg(exe),
    )
}


fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Generates the macOS `/Library/LaunchDaemons/io.p2p-vpn.daemon.plist` XML file.
pub fn render_launchd_daemon_plist(
    exe: &Path,
    config_path: &Path,
    control_sock: &Path,
    sock_uid: Option<u32>,
    sock_gid: Option<u32>,
) -> String {
    let env_section = if let (Some(uid), Some(gid)) = (sock_uid, sock_gid) {
        format!(
            "  <key>EnvironmentVariables</key>\n\
             \x20 <dict>\n\
             \x20   <key>P2P_VPN_SOCK_UID</key>\n\
             \x20   <string>{uid}</string>\n\
             \x20   <key>P2P_VPN_SOCK_GID</key>\n\
             \x20   <string>{gid}</string>\n\
             \x20 </dict>\n"
        )
    } else {
        String::new()
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
           <key>Label</key>\n\
           <string>{LAUNCHD_DAEMON_LABEL}</string>\n\
           <key>ProgramArguments</key>\n\
           <array>\n\
             <string>{}</string>\n\
             <string>up</string>\n\
             <string>--config</string>\n\
             <string>{}</string>\n\
             <string>--control-sock</string>\n\
             <string>{}</string>\n\
           </array>\n\
         {env_section}\
           <key>RunAtLoad</key>\n\
           <true/>\n\
           <key>KeepAlive</key>\n\
           <true/>\n\
           <key>StandardOutPath</key>\n\
           <string>/var/log/p2p-vpn.log</string>\n\
           <key>StandardErrorPath</key>\n\
           <string>/var/log/p2p-vpn.log</string>\n\
         </dict>\n\
         </plist>\n",
        xml_escape(&exe.to_string_lossy()),
        xml_escape(&config_path.to_string_lossy()),
        xml_escape(&control_sock.to_string_lossy()),
    )
}

/// Generates the macOS per-user `~/Library/LaunchAgents/io.p2p-vpn.ui.plist` login item.
pub fn render_launchd_agent_plist(exe: &Path) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
           <key>Label</key>\n\
           <string>{LAUNCHD_AGENT_LABEL}</string>\n\
           <key>ProgramArguments</key>\n\
           <array>\n\
             <string>{}</string>\n\
             <string>ui</string>\n\
             <string>--minimized</string>\n\
           </array>\n\
           <key>RunAtLoad</key>\n\
           <true/>\n\
         </dict>\n\
         </plist>\n",
        xml_escape(&exe.to_string_lossy()),
    )
}

fn sh_dquote_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '"' | '$' | '`') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn bsd_env_prefix(sock_uid: Option<u32>, sock_gid: Option<u32>) -> String {
    match (sock_uid, sock_gid) {
        (Some(uid), Some(gid)) => {
            format!("/usr/bin/env P2P_VPN_SOCK_UID={uid} P2P_VPN_SOCK_GID={gid} ")
        }
        _ => String::new(),
    }
}

/// Generates the FreeBSD `/usr/local/etc/rc.d/p2p_vpn` rc.d script.
pub fn render_freebsd_rc_script(
    exe: &Path,
    config_path: &Path,
    control_sock: &Path,
    sock_uid: Option<u32>,
    sock_gid: Option<u32>,
) -> String {
    let env_prefix = bsd_env_prefix(sock_uid, sock_gid);
    format!(
        "#!/bin/sh\n\
         \n\
         # PROVIDE: {BSD_RC_SERVICE_NAME}\n\
         # REQUIRE: NETWORKING\n\
         # KEYWORD: shutdown\n\
         \n\
         . /etc/rc.subr\n\
         \n\
         name=\"{BSD_RC_SERVICE_NAME}\"\n\
         rcvar=\"{BSD_RC_SERVICE_NAME}_enable\"\n\
         command=\"/usr/sbin/daemon\"\n\
         pidfile=\"{BSD_PID_PATH}\"\n\
         start_cmd=\"{BSD_RC_SERVICE_NAME}_start\"\n\
         \n\
         {BSD_RC_SERVICE_NAME}_start()\n\
         {{\n\
         \t/usr/sbin/daemon -f -r -S -T p2p-vpn -P \"${{pidfile}}\" -- {env_prefix}{} up --config {} --control-sock {}\n\
         }}\n\
         \n\
         load_rc_config \"$name\"\n\
         : ${{{BSD_RC_SERVICE_NAME}_enable:=NO}}\n\
         run_rc_command \"$1\"\n",
        shell_quote(&exe.to_string_lossy()),
        shell_quote(&config_path.to_string_lossy()),
        shell_quote(&control_sock.to_string_lossy()),
    )
}

/// Generates the OpenBSD `/etc/rc.d/p2p_vpn` rc.d script.
pub fn render_openbsd_rc_script(
    exe: &Path,
    config_path: &Path,
    control_sock: &Path,
    sock_uid: Option<u32>,
    sock_gid: Option<u32>,
) -> String {
    let flags = format!(
        "up --config {} --control-sock {}",
        shell_quote(&config_path.to_string_lossy()),
        shell_quote(&control_sock.to_string_lossy()),
    );
    let rc_start = match (sock_uid, sock_gid) {
        (Some(uid), Some(gid)) => format!(
            "\nrc_start() {{\n\
             \trc_exec \"env P2P_VPN_SOCK_UID={uid} P2P_VPN_SOCK_GID={gid} ${{daemon}} ${{daemon_flags}}\"\n\
             }}\n"
        ),
        _ => String::new(),
    };
    format!(
        "#!/bin/ksh\n\
         \n\
         daemon=\"{}\"\n\
         daemon_flags=\"{}\"\n\
         \n\
         . /etc/rc.d/rc.subr\n\
         \n\
         rc_bg=YES\n\
         rc_reload=NO\n\
         {rc_start}\n\
         rc_cmd $1\n",
        sh_dquote_escape(&exe.to_string_lossy()),
        sh_dquote_escape(&flags),
    )
}

/// Generates the NetBSD `/etc/rc.d/p2p_vpn` rc.d script.
pub fn render_netbsd_rc_script(
    exe: &Path,
    config_path: &Path,
    control_sock: &Path,
    sock_uid: Option<u32>,
    sock_gid: Option<u32>,
) -> String {
    let env_prefix = bsd_env_prefix(sock_uid, sock_gid);
    format!(
        "#!/bin/sh\n\
         \n\
         # PROVIDE: {BSD_RC_SERVICE_NAME}\n\
         # REQUIRE: NETWORKING\n\
         \n\
         . /etc/rc.subr\n\
         \n\
         name=\"{BSD_RC_SERVICE_NAME}\"\n\
         rcvar=\"${{name}}\"\n\
         command=\"{}\"\n\
         pidfile=\"{BSD_PID_PATH}\"\n\
         start_cmd=\"{BSD_RC_SERVICE_NAME}_start\"\n\
         \n\
         {BSD_RC_SERVICE_NAME}_start()\n\
         {{\n\
         \t/usr/bin/nohup {env_prefix}{} up --config {} --control-sock {} </dev/null >/dev/null 2>&1 &\n\
         \techo \"$!\" > \"${{pidfile}}\"\n\
         }}\n\
         \n\
         load_rc_config \"$name\"\n\
         run_rc_command \"$1\"\n",
        sh_dquote_escape(&exe.to_string_lossy()),
        shell_quote(&exe.to_string_lossy()),
        shell_quote(&config_path.to_string_lossy()),
        shell_quote(&control_sock.to_string_lossy()),
    )
}

/// Formats the Windows `HKCU\Software\Classes\dpvn\shell\open\command` value.
pub fn format_windows_uri_command(exe: &Path) -> String {
    format!("\"{}\" ui \"%1\"", exe.to_string_lossy())
}

/// Formats the Windows `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value.
pub fn format_windows_autostart_command(exe: &Path) -> String {
    format!("\"{}\" ui --minimized", exe.to_string_lossy())
}
fn xdg_data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
}

fn xdg_config_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
}

pub fn desktop_entry_path() -> Option<PathBuf> {
    Some(xdg_data_home()?.join("applications").join(DESKTOP_ENTRY_NAME))
}

pub fn icon_path() -> Option<PathBuf> {
    Some(
        xdg_data_home()?
            .join("icons/hicolor/scalable/apps")
            .join("p2p-vpn.svg"),
    )
}

pub fn autostart_entry_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from)?;
        return Some(
            home.join("Library")
                .join("LaunchAgents")
                .join(format!("{LAUNCHD_AGENT_LABEL}.plist")),
        );
    }
    #[cfg(not(target_os = "macos"))]
    {
        Some(xdg_config_home()?.join("autostart").join(AUTOSTART_ENTRY_NAME))
    }
}

/// Returns `(uid, gid)` of the current process on Unix without unsafe code.
#[cfg(target_os = "linux")]
pub fn current_uid_gid() -> Option<(u32, u32)> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata("/proc/self").ok()?;
    Some((meta.uid(), meta.gid()))
}

#[cfg(all(unix, not(target_os = "linux")))]
pub fn current_uid_gid() -> Option<(u32, u32)> {
    let u = Command::new("/usr/bin/id").arg("-u").output().ok()?;
    let g = Command::new("/usr/bin/id").arg("-g").output().ok()?;
    if !u.status.success() || !g.status.success() {
        return None;
    }
    let uid = String::from_utf8_lossy(&u.stdout).trim().parse::<u32>().ok()?;
    let gid = String::from_utf8_lossy(&g.stdout).trim().parse::<u32>().ok()?;
    Some((uid, gid))
}

#[cfg(not(unix))]
pub fn current_uid_gid() -> Option<(u32, u32)> {
    None
}

/// Resolves `(uid, gid)` for `DOAS_USER` when invoked via OpenBSD/BSD `doas`.
#[cfg(unix)]
pub fn doas_user_uid_gid() -> Option<(u32, u32)> {
    let user = std::env::var("DOAS_USER").ok()?;
    if user.is_empty() || user == "root" {
        return None;
    }
    let id_bin = if Path::new("/usr/bin/id").is_file() {
        "/usr/bin/id"
    } else {
        "id"
    };
    let u = Command::new(id_bin).args(["-u", "--", &user]).output().ok()?;
    let g = Command::new(id_bin).args(["-g", "--", &user]).output().ok()?;
    if !u.status.success() || !g.status.success() {
        return None;
    }
    let uid = String::from_utf8_lossy(&u.stdout).trim().parse::<u32>().ok()?;
    let gid = String::from_utf8_lossy(&g.stdout).trim().parse::<u32>().ok()?;
    Some((uid, gid))
}

/// Resolves the desktop user `(uid, gid)` who should own the control socket.
pub fn resolve_socket_owner(explicit_uid: Option<u32>, explicit_gid: Option<u32>) -> (Option<u32>, Option<u32>) {
    if let (Some(u), Some(g)) = (explicit_uid, explicit_gid) {
        return (Some(u), Some(g));
    }
    if let (Ok(u), Ok(g)) = (std::env::var("SUDO_UID"), std::env::var("SUDO_GID"))
        && let (Ok(u), Ok(g)) = (u.parse::<u32>(), g.parse::<u32>())
    {
        return (Some(u), Some(g));
    }
    #[cfg(unix)]
    if let Some((u, g)) = doas_user_uid_gid() {
        return (Some(u), Some(g));
    }
    if let Some((u, g)) = current_uid_gid()
        && u != 0
    {
        return (Some(u), Some(g));
    }
    (None, None)
}

/// Checks whether the OS service manager, service unit, tray autostart, and `dpvn:` handler are installed.
pub fn probe_status() -> ServiceStatus {
    let mut s = ServiceStatus::default();
    #[cfg(target_os = "linux")]
    {
        s.tray_autostart = autostart_entry_path().is_some_and(|p| p.exists());
        s.uri_handler_installed = desktop_entry_path().is_some_and(|p| p.exists());
        s.systemd_available = Path::new("/run/systemd/system").exists()
            && Command::new("systemctl")
                .arg("--version")
                .output()
                .is_ok_and(|o| o.status.success());
        s.installed = Path::new(SYSTEMD_UNIT_PATH).exists()
            || Path::new(SYSTEMD_RUNTIME_UNIT_PATH).exists();
        if s.systemd_available && s.installed {
            s.active = Command::new("systemctl")
                .args(["is-active", "--quiet", SYSTEMD_UNIT_NAME])
                .status()
                .is_ok_and(|st| st.success());
            s.enabled = Command::new("systemctl")
                .args(["is-enabled", "--quiet", SYSTEMD_UNIT_NAME])
                .status()
                .is_ok_and(|st| st.success());
        }
    }
    #[cfg(target_os = "macos")]
    {
        s.tray_autostart = autostart_entry_path().is_some_and(|p| p.exists());
        s.systemd_available = Path::new("/bin/launchctl").exists();
        s.installed = Path::new(LAUNCHD_DAEMON_PLIST_PATH).exists();
        s.enabled = s.installed;
        if s.installed {
            let target = format!("system/{LAUNCHD_DAEMON_LABEL}");
            s.active = Command::new("/bin/launchctl")
                .args(["print", &target])
                .output()
                .is_ok_and(|o| {
                    o.status.success()
                        && String::from_utf8_lossy(&o.stdout).contains("state = running")
                });
        }
    }
    #[cfg(target_os = "freebsd")]
    {
        s.tray_autostart = autostart_entry_path().is_some_and(|p| p.exists());
        s.uri_handler_installed = desktop_entry_path().is_some_and(|p| p.exists());
        s.systemd_available = Path::new("/usr/sbin/service").exists();
        s.installed = Path::new(FREEBSD_RC_SCRIPT_PATH).exists();
        if s.systemd_available && s.installed {
            s.active = Command::new("/usr/sbin/service")
                .args([BSD_RC_SERVICE_NAME, "onestatus"])
                .output()
                .is_ok_and(|o| o.status.success());
            s.enabled = Command::new("/usr/sbin/service")
                .args([BSD_RC_SERVICE_NAME, "enabled"])
                .output()
                .is_ok_and(|o| o.status.success());
        }
    }
    #[cfg(target_os = "openbsd")]
    {
        s.tray_autostart = autostart_entry_path().is_some_and(|p| p.exists());
        s.uri_handler_installed = desktop_entry_path().is_some_and(|p| p.exists());
        s.systemd_available = Path::new("/usr/sbin/rcctl").exists();
        s.installed = Path::new(OPENBSD_RC_SCRIPT_PATH).exists();
        if s.systemd_available && s.installed {
            s.active = Command::new("/usr/sbin/rcctl")
                .args(["check", BSD_RC_SERVICE_NAME])
                .output()
                .is_ok_and(|o| o.status.success());
            s.enabled = Command::new("/usr/sbin/rcctl")
                .args(["get", BSD_RC_SERVICE_NAME, "status"])
                .output()
                .is_ok_and(|o| o.status.success());
        }
    }
    #[cfg(target_os = "netbsd")]
    {
        s.tray_autostart = autostart_entry_path().is_some_and(|p| p.exists());
        s.uri_handler_installed = desktop_entry_path().is_some_and(|p| p.exists());
        s.systemd_available = Path::new("/etc/rc.subr").exists();
        s.installed = Path::new(NETBSD_RC_SCRIPT_PATH).exists();
        if s.systemd_available && s.installed {
            s.active = Command::new(NETBSD_RC_SCRIPT_PATH)
                .arg("onestatus")
                .output()
                .is_ok_and(|o| o.status.success());
            s.enabled = Path::new(NETBSD_RC_CONF_PATH).exists();
        }
    }
    #[cfg(target_os = "windows")]
    {
        s.systemd_available = false; // Full Windows SCM entrypoint requires windows-service crate.
        if let Ok(out) = Command::new("sc.exe")
            .args(["query", WINDOWS_SERVICE_NAME])
            .output()
            && out.status.success()
        {
            let body = String::from_utf8_lossy(&out.stdout);
            s.installed = true;
            s.active = body.contains("RUNNING");
        }
        s.tray_autostart = Command::new("reg.exe")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "p2p-vpn",
            ])
            .output()
            .is_ok_and(|o| o.status.success());
        s.uri_handler_installed = Command::new("reg.exe")
            .args(["query", r"HKCU\Software\Classes\dpvn\shell\open\command"])
            .output()
            .is_ok_and(|o| o.status.success());
    }
    s
}

// Desktop entries and services must start the packaged launcher (e.g. Nix
// `bin/p2p-vpn`), not the raw ELF behind its PATH wrapper (`libexec/p2p-vpn`).
fn resolve_launcher_executable(env_launcher: Option<PathBuf>, current_exe: PathBuf) -> PathBuf {
    if let Some(path) = env_launcher
        && path.is_absolute()
        && path.is_file()
    {
        return path;
    }
    // `sudo` and `pkexec` strip `P2P_VPN_LAUNCHER`; recover `<prefix>/bin/<name>`
    // when running the wrapped ELF at `<prefix>/libexec/<name>`.
    if let Some(name) = current_exe.file_name()
        && let Some(parent) = current_exe.parent()
        && parent.file_name().is_some_and(|d| d == "libexec")
        && let Some(prefix) = parent.parent()
    {
        let sibling = prefix.join("bin").join(name);
        if sibling.is_file() {
            return sibling;
        }
    }
    current_exe
}

fn launcher_executable() -> Result<PathBuf> {
    let current = std::env::current_exe().context("locating p2p-vpn executable")?;
    #[cfg(target_os = "linux")]
    let env_launcher = std::env::var_os("P2P_VPN_LAUNCHER").map(PathBuf::from);
    #[cfg(not(target_os = "linux"))]
    let env_launcher = None;
    Ok(resolve_launcher_executable(env_launcher, current))
}

#[cfg(any(target_os = "linux", test))]
fn validate_systemd_socket_path(
    config_path: &Path,
    control_sock: &Path,
    config_uid: u32,
) -> Result<()> {
    if config_uid != 0 && control_sock.parent() == Some(Path::new("/run")) {
        bail!(
            "service runs as uid {config_uid} to read {} and cannot bind {} directly in /run; use {} or omit --control-sock",
            config_path.display(),
            control_sock.display(),
            crate::config::default_service_control_socket_path().display(),
        );
    }
    Ok(())
}

/// Installs the user-level `.desktop` entry, SVG icon, and `x-scheme-handler/dpvn` association.
/// Needs no root privileges; skips rewriting if already up-to-date.
pub fn ensure_desktop_integration() -> Result<()> {
    ensure_desktop_integration_for(&launcher_executable()?)
}

pub fn ensure_desktop_integration_for(exe: &Path) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        let cmd_val = format_windows_uri_command(exe);
        run_cmd(
            Command::new("reg.exe").args([
                "add",
                r"HKCU\Software\Classes\dpvn",
                "/ve",
                "/d",
                "URL:p2p-vpn Invite",
                "/f",
            ]),
            "reg.exe add dpvn class",
        )?;
        run_cmd(
            Command::new("reg.exe").args([
                "add",
                r"HKCU\Software\Classes\dpvn",
                "/v",
                "URL Protocol",
                "/d",
                "",
                "/f",
            ]),
            "reg.exe add dpvn URL Protocol",
        )?;
        run_cmd(
            Command::new("reg.exe").args([
                "add",
                r"HKCU\Software\Classes\dpvn\shell\open\command",
                "/ve",
                "/d",
                &cmd_val,
                "/f",
            ]),
            "reg.exe add dpvn command",
        )?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        let _ = exe;
        // macOS registers `dpvn:` via the app bundle's Info.plist (`CFBundleURLTypes`).
        return Ok(());
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let Some(desktop_path) = desktop_entry_path() else {
            return Ok(());
        };
        if let Some(icon) = icon_path()
            && !icon.is_symlink()
            && std::fs::read_to_string(&icon).ok().as_deref() != Some(APP_ICON_SVG)
        {
            if let Some(dir) = icon.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&icon, APP_ICON_SVG);
        }

        let content = render_desktop_entry(exe);
        let unchanged = std::fs::read_to_string(&desktop_path).ok().as_deref() == Some(&content);
        if !unchanged {
            if let Some(dir) = desktop_path.parent() {
                std::fs::create_dir_all(dir)
                    .with_context(|| format!("creating {}", dir.display()))?;
            }
            std::fs::write(&desktop_path, &content)
                .with_context(|| format!("writing {}", desktop_path.display()))?;
            if let Some(apps_dir) = desktop_path.parent() {
                let _ = Command::new("update-desktop-database")
                    .arg(apps_dir)
                    .output();
            }
            let _ = Command::new("xdg-mime")
                .args(["default", DESKTOP_ENTRY_NAME, "x-scheme-handler/dpvn"])
                .output();
        }
        Ok(())
    }
}

/// Enables or disables starting the UI minimized in the system tray on desktop login.
pub fn set_tray_autostart(enabled: bool) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        if enabled {
            let exe = std::env::current_exe().context("locating p2p-vpn executable")?;
            let val = format_windows_autostart_command(&exe);
            run_cmd(
                Command::new("reg.exe").args([
                    "add",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "p2p-vpn",
                    "/t",
                    "REG_SZ",
                    "/d",
                    &val,
                    "/f",
                ]),
                "reg.exe add Run key",
            )?;
        } else {
            let _ = Command::new("reg.exe")
                .args([
                    "delete",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "p2p-vpn",
                    "/f",
                ])
                .output();
        }
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        let path = autostart_entry_path().context("cannot determine LaunchAgents directory")?;
        if enabled {
            let exe = std::env::current_exe().context("locating p2p-vpn executable")?;
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)
                    .with_context(|| format!("creating {}", dir.display()))?;
            }
            std::fs::write(&path, render_launchd_agent_plist(&exe))
                .with_context(|| format!("writing {}", path.display()))?;
        } else if path.exists() {
            std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
        }
        return Ok(());
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let path = autostart_entry_path().context("cannot determine XDG autostart directory")?;
        if enabled {
            let exe = launcher_executable()?;
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)
                    .with_context(|| format!("creating {}", dir.display()))?;
            }
            std::fs::write(&path, render_autostart_entry(&exe))
                .with_context(|| format!("writing {}", path.display()))?;
        } else if path.exists() {
            std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
        }
        Ok(())
    }
}
/// Returns `true` if the current process is running as UID 0.
pub fn is_root() -> bool {
    current_uid_gid().is_some_and(|(u, _)| u == 0)
}

/// Privilege elevation method used when running root-only systemd operations.
pub enum Elevation {
    /// System polkit agent (`pkexec`).
    Pkexec,
    /// `sudo -S` with a user-supplied password piped via stdin (zeroed on drop).
    SudoPassword(String),
}

/// Structured failure from [`run_service_action_with`] so the UI can distinguish
/// user cancellation in Polkit from a missing Polkit agent (which triggers the
/// in-app `sudo` fallback modal).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ElevationError {
    /// User dismissed/cancelled the native Polkit prompt (`pkexec` exit 126).
    Dismissed,
    /// `pkexec` is unavailable or no Polkit authentication agent is running.
    NoPolkitAgent(String),
    /// Any other authentication or `systemctl` failure.
    Failed(String),
}

impl std::fmt::Display for ElevationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Dismissed => f.write_str("authentication cancelled"),
            Self::NoPolkitAgent(msg) | Self::Failed(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for ElevationError {}

impl std::fmt::Debug for Elevation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pkexec => f.write_str("Elevation::Pkexec"),
            Self::SudoPassword(_) => f.write_str("Elevation::SudoPassword(<redacted>)"),
        }
    }
}
impl Drop for Elevation {
    fn drop(&mut self) {
        if let Self::SudoPassword(pw) = self {
            let mut bytes = std::mem::take(pw).into_bytes();
            bytes.fill(0);
        }
    }
}

#[cfg(unix)]
fn find_helper(name: &str) -> Option<PathBuf> {
    // On NixOS setuid wrappers live in `/run/wrappers/bin`, ahead of non-setuid store paths.
    // On *BSD third-party tools live in `/usr/local/bin` (FreeBSD/OpenBSD) or `/usr/pkg/bin` (NetBSD).
    for candidate in [
        format!("/run/wrappers/bin/{name}"),
        format!("/usr/bin/{name}"),
        format!("/usr/local/bin/{name}"),
        format!("/usr/pkg/bin/{name}"),
        format!("/bin/{name}"),
    ] {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return Some(p);
        }
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(name))
            .find(|p| p.is_file())
    })
}

/// Whether `sudo` is installed and usable for password-based elevation.
pub fn sudo_available() -> bool {
    #[cfg(unix)]
    {
        find_helper("sudo").is_some()
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Whether native OS elevation (`pkexec` on Linux/*BSD, `osascript` admin sheet on macOS) is available.
pub fn pkexec_available() -> bool {
    #[cfg(any(
        target_os = "linux",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
    ))]
    {
        find_helper("pkexec").is_some()
    }
    #[cfg(target_os = "macos")]
    {
        Path::new("/usr/bin/osascript").exists()
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
    )))]
    {
        false
    }
}

fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'-' | b'_' | b':' | b'=')
        })
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Builds the exact `(program, args)` invoked as root for a [`ServiceAction`].
pub fn service_action_command(
    action: ServiceAction,
    exe: &Path,
    config_path: &Path,
    control_sock: &Path,
    start_now: bool,
) -> (PathBuf, Vec<OsString>) {
    match action {
        ServiceAction::Install => {
            let (uid, gid) = resolve_socket_owner(None, None);
            let mut args: Vec<OsString> = vec![
                "service".into(),
                "install".into(),
                "--config".into(),
                config_path.as_os_str().to_os_string(),
                "--control-sock".into(),
                control_sock.as_os_str().to_os_string(),
                "--exe".into(),
                exe.as_os_str().to_os_string(),
                "--no-tray".into(),
            ];
            if let (Some(u), Some(g)) = (uid, gid) {
                args.push("--uid".into());
                args.push(u.to_string().into());
                args.push("--gid".into());
                args.push(g.to_string().into());
            }
            if !start_now {
                args.push("--no-start".into());
            }
            (exe.to_path_buf(), args)
        }
        ServiceAction::Uninstall => (
            exe.to_path_buf(),
            vec!["service".into(), "uninstall".into(), "--no-tray".into()],
        ),
        ServiceAction::Start | ServiceAction::Stop | ServiceAction::Restart => {
            #[cfg(target_os = "macos")]
            {
                let target = format!("system/{LAUNCHD_DAEMON_LABEL}");
                let args: Vec<OsString> = match action {
                    ServiceAction::Start => {
                        vec!["bootstrap".into(), "system".into(), LAUNCHD_DAEMON_PLIST_PATH.into()]
                    }
                    ServiceAction::Stop => vec!["bootout".into(), target.into()],
                    ServiceAction::Restart => vec!["kickstart".into(), "-k".into(), target.into()],
                    _ => unreachable!(),
                };
                (PathBuf::from("/bin/launchctl"), args)
            }
            #[cfg(target_os = "freebsd")]
            {
                let verb = match action {
                    ServiceAction::Start => "onestart",
                    ServiceAction::Stop => "onestop",
                    ServiceAction::Restart => "onerestart",
                    _ => unreachable!(),
                };
                (
                    PathBuf::from("/usr/sbin/service"),
                    vec![BSD_RC_SERVICE_NAME.into(), verb.into()],
                )
            }
            #[cfg(target_os = "openbsd")]
            {
                let verb = match action {
                    ServiceAction::Start => "start",
                    ServiceAction::Stop => "stop",
                    ServiceAction::Restart => "restart",
                    _ => unreachable!(),
                };
                (
                    PathBuf::from("/usr/sbin/rcctl"),
                    vec![verb.into(), BSD_RC_SERVICE_NAME.into()],
                )
            }
            #[cfg(target_os = "netbsd")]
            {
                let verb = match action {
                    ServiceAction::Start => "onestart",
                    ServiceAction::Stop => "onestop",
                    ServiceAction::Restart => "onerestart",
                    _ => unreachable!(),
                };
                (PathBuf::from(NETBSD_RC_SCRIPT_PATH), vec![verb.into()])
            }
            #[cfg(not(any(
                target_os = "macos",
                target_os = "freebsd",
                target_os = "openbsd",
                target_os = "netbsd",
            )))]
            {
                let verb = match action {
                    ServiceAction::Start => "start",
                    ServiceAction::Stop => "stop",
                    ServiceAction::Restart => "restart",
                    _ => unreachable!(),
                };
                (
                    PathBuf::from("systemctl"),
                    vec![verb.into(), SYSTEMD_UNIT_NAME.into()],
                )
            }
        }
    }
}

/// Named desktop meshes are transient units. Starting one must never rewrite
/// or stop the machine's installed p2p-vpn.service.
#[cfg(target_os = "linux")]
pub struct ProfileCommand {
    program: PathBuf,
    args: Vec<OsString>,
}

#[cfg(target_os = "linux")]
impl ProfileCommand {
    fn unit(name: &str) -> String {
        format!("p2p-vpn-mesh-{name}.service")
    }

    pub fn active(name: &str) -> bool {
        Command::new("systemctl")
            .args(["is-active", "--quiet", &Self::unit(name)])
            .status()
            .is_ok_and(|status| status.success())
    }

    pub fn new(name: &str, action: ServiceAction, config: &Path, sock: &Path) -> Result<Self> {
        let name = crate::config::sanitize_profile_name(name)?;
        let unit = Self::unit(&name);
        let (helper, args) = match action {
            ServiceAction::Start => {
                let mut args: Vec<OsString> = vec![
                    "--collect".into(),
                    "--service-type=exec".into(),
                    format!("--unit={unit}").into(),
                    "--property=AmbientCapabilities=CAP_NET_ADMIN".into(),
                    "--property=CapabilityBoundingSet=CAP_NET_ADMIN".into(),
                ];
                let (uid, gid) = current_uid_gid().context("determining desktop user")?;
                args.push(format!("--uid={uid}").into());
                args.push(format!("--gid={gid}").into());
                args.extend([
                    "--".into(),
                    launcher_executable()?.into_os_string(),
                    "up".into(),
                    "--config".into(),
                    config.as_os_str().to_owned(),
                    "--control-sock".into(),
                    sock.as_os_str().to_owned(),
                ]);
                ("systemd-run", args)
            }
            ServiceAction::Stop => ("systemctl", vec!["stop".into(), unit.into()]),
            _ => bail!("named meshes support only start and stop"),
        };
        let program = find_helper(helper).with_context(|| format!("{helper} not found"))?;
        Ok(Self { program, args })
    }

    pub fn preview(&self) -> String {
        format_elevated_command(&self.program, &self.args)
    }

    pub fn run(self, elevation: Elevation) -> std::result::Result<(), ElevationError> {
        if is_root() {
            return run_cmd(Command::new(&self.program).args(self.args), "mesh service")
                .map_err(|e| ElevationError::Failed(format!("{e:#}")));
        }
        run_elevated_typed(&self.program, &self.args, elevation, true)
    }
}

/// Formats the exact shell command shown and copied in the privilege prompt.
pub fn format_sudo_command(
    action: ServiceAction,
    config_path: &Path,
    control_sock: &Path,
) -> String {
    let exe = launcher_executable().unwrap_or_else(|_| PathBuf::from("p2p-vpn"));
    let (prog, args) = service_action_command(action, &exe, config_path, control_sock, true);
    format_elevated_command(&prog, &args)
}

fn format_elevated_command(prog: &Path, args: &[OsString]) -> String {
    #[cfg(target_os = "openbsd")]
    let prefix = if find_helper("sudo").is_none() && find_helper("doas").is_some() {
        "doas"
    } else {
        "sudo"
    };
    #[cfg(not(target_os = "openbsd"))]
    let prefix = "sudo";
    let mut out = format!("{prefix} {}", shell_quote(&prog.to_string_lossy()));
    for a in args {
        out.push(' ');
        out.push_str(&shell_quote(&a.to_string_lossy()));
    }
    out
}

fn format_cmd_error(out: &std::process::Output, label: &str) -> anyhow::Error {
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let detail = if !stderr.is_empty() { stderr } else { stdout };
    if detail.is_empty() {
        anyhow::anyhow!("{label} exited with {}", out.status)
    } else {
        anyhow::anyhow!("{label}: {detail}")
    }
}

fn run_cmd(cmd: &mut Command, label: &str) -> Result<()> {
    let out = cmd.output().with_context(|| format!("running {label}"))?;
    if !out.status.success() {
        return Err(format_cmd_error(&out, label));
    }
    Ok(())
}

/// Classifies a non-zero `pkexec` exit into cancellation, missing polkit agent, or error.
pub fn classify_pkexec_failure(code: Option<i32>, detail: &str) -> ElevationError {
    let lower = detail.to_ascii_lowercase();
    if lower.contains("request dismissed") || lower.contains("dialog dismissed") {
        return ElevationError::Dismissed;
    }
    if lower.contains("no authentication agent")
        || lower.contains("could not connect to session bus")
        || (lower.contains("polkit") && lower.contains("not running"))
        || (code == Some(127)
            && (lower.contains("not authorized")
                || lower.contains("authentication")
                || detail.is_empty()))
    {
        let msg = if detail.is_empty() {
            "no polkit authentication agent found".into()
        } else {
            format!("pkexec: {detail}")
        };
        return ElevationError::NoPolkitAgent(msg);
    }
    if code == Some(126) {
        return ElevationError::Dismissed;
    }
    let msg = if detail.is_empty() {
        match code {
            Some(c) => format!("pkexec exited with status {c}"),
            None => "pkexec terminated by signal".into(),
        }
    } else {
        format!("pkexec: {detail}")
    };
    ElevationError::Failed(msg)
}

#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
))]
fn run_elevated_typed(
    prog: &Path,
    args: &[OsString],
    mut elevation: Elevation,
    disable_internal_agent: bool,
) -> std::result::Result<(), ElevationError> {
    match &mut elevation {
        Elevation::Pkexec => {
            let Some(pkexec) = find_helper("pkexec") else {
                return Err(ElevationError::NoPolkitAgent("pkexec not found".into()));
            };
            let mut cmd = Command::new(&pkexec);
            if disable_internal_agent {
                // Prevent `pkexec` from hijacking a parent terminal with `pkttyagent` when no
                // graphical Polkit agent is running — return `NoPolkitAgent` so the UI falls back
                // to its in-app password dialog instead.
                cmd.arg("--disable-internal-agent");
            }
            cmd.arg(prog).args(args).stdin(Stdio::null());
            let out = cmd.output().map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    ElevationError::NoPolkitAgent(format!("pkexec: {e}"))
                } else {
                    ElevationError::Failed(format!("running pkexec: {e}"))
                }
            })?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let detail = if !stderr.is_empty() { stderr } else { stdout };
                return Err(classify_pkexec_failure(out.status.code(), &detail));
            }
            Ok(())
        }
        Elevation::SudoPassword(pw) => {
            let sudo = find_helper("sudo").unwrap_or_else(|| PathBuf::from("sudo"));
            let mut child = Command::new(&sudo)
                .args(["-S", "-p", "", "--"])
                .arg(prog)
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| ElevationError::Failed(format!("running sudo: {e}")))?;

            if let Some(mut stdin) = child.stdin.take() {
                let mut buf = std::mem::take(pw).into_bytes();
                buf.push(b'\n');
                let write_res = stdin.write_all(&buf);
                let _ = stdin.flush();
                buf.fill(0);
                drop(stdin);
                if let Err(e) = write_res
                    && e.kind() != std::io::ErrorKind::BrokenPipe
                {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ElevationError::Failed(format!(
                        "writing password to sudo: {e}"
                    )));
                }
            } else {
                let mut buf = std::mem::take(pw).into_bytes();
                buf.fill(0);
            }

            let out = child
                .wait_with_output()
                .map_err(|e| ElevationError::Failed(format!("waiting for sudo: {e}")))?;
            if !out.status.success() {
                return Err(ElevationError::Failed(format_cmd_error(&out, "sudo").to_string()));
            }
            Ok(())
        }
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
))]
fn run_elevated(prog: &Path, args: &[OsString], elevation: Elevation) -> Result<()> {
    if matches!(elevation, Elevation::Pkexec) {
        // Interactive CLI path: inherit stdio so `pkttyagent` works cleanly if no GUI agent runs.
        let pkexec = find_helper("pkexec").unwrap_or_else(|| PathBuf::from("pkexec"));
        let status = Command::new(&pkexec)
            .arg(prog)
            .args(args)
            .status()
            .context("running pkexec")?;
        if !status.success() {
            bail!("pkexec exited with {status}");
        }
        return Ok(());
    }
    run_elevated_typed(prog, args, elevation, false).map_err(anyhow::Error::new)
}
/// Runs a [`ServiceAction`], elevating via `elevation` when not already root.
pub fn run_service_action_with(
    action: ServiceAction,
    config_path: &Path,
    control_sock: &Path,
    elevation: Elevation,
) -> std::result::Result<(), ElevationError> {
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
    )))]
    {
        let _ = (action, config_path, control_sock, elevation);
        Err(ElevationError::Failed(
            "background service control is not yet implemented on this OS".into(),
        ))
    }
    #[cfg(target_os = "macos")]
    {
        if is_root() {
            let res = match action {
                ServiceAction::Install => {
                    install_systemd_service(config_path, control_sock, None, None, None, true)
                }
                ServiceAction::Uninstall => uninstall_systemd_service(),
                ServiceAction::Start | ServiceAction::Stop | ServiceAction::Restart => {
                    control_systemd_service(action)
                }
            };
            return res.map_err(|e| ElevationError::Failed(format!("{e:#}")));
        }
        let exe = std::env::current_exe()
            .map_err(|e| ElevationError::Failed(format!("locating p2p-vpn executable: {e}")))?;
        let (prog, args) = service_action_command(action, &exe, config_path, control_sock, true);
        let mut elevation = elevation;
        match &mut elevation {
            Elevation::Pkexec => {
                // Native macOS Touch ID / password sheet via osascript.
                let mut shell_cmd = shell_quote(&prog.to_string_lossy());
                for a in &args {
                    shell_cmd.push(' ');
                    shell_cmd.push_str(&shell_quote(&a.to_string_lossy()));
                }
                let escaped = shell_cmd.replace('\\', "\\\\").replace('"', "\\\"");
                let script = format!("do shell script \"{escaped}\" with administrator privileges");
                let out = Command::new("/usr/bin/osascript")
                    .args(["-e", &script])
                    .output()
                    .map_err(|e| ElevationError::Failed(format!("running osascript: {e}")))?;
                if !out.status.success() {
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    if stderr.contains("(-128)") || stderr.to_ascii_lowercase().contains("cancel") {
                        return Err(ElevationError::Dismissed);
                    }
                    return Err(ElevationError::Failed(format_cmd_error(&out, "osascript").to_string()));
                }
                Ok(())
            }
            Elevation::SudoPassword(pw) => {
                let sudo = find_helper("sudo").unwrap_or_else(|| PathBuf::from("/usr/bin/sudo"));
                let mut child = Command::new(&sudo)
                    .args(["-S", "-p", "", "--"])
                    .arg(&prog)
                    .args(&args)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .map_err(|e| ElevationError::Failed(format!("running sudo: {e}")))?;
                if let Some(mut stdin) = child.stdin.take() {
                    let mut buf = std::mem::take(pw).into_bytes();
                    buf.push(b'\n');
                    let _ = stdin.write_all(&buf);
                    let _ = stdin.flush();
                    buf.fill(0);
                }
                let out = child
                    .wait_with_output()
                    .map_err(|e| ElevationError::Failed(format!("waiting for sudo: {e}")))?;
                if !out.status.success() {
                    return Err(ElevationError::Failed(format_cmd_error(&out, "sudo").to_string()));
                }
                Ok(())
            }
        }
    }
    #[cfg(any(
        target_os = "linux",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
    ))]
    {
        if is_root() {
            let res = match action {
                ServiceAction::Install => {
                    install_systemd_service(config_path, control_sock, None, None, None, true)
                }
                ServiceAction::Uninstall => uninstall_systemd_service(),
                ServiceAction::Start | ServiceAction::Stop | ServiceAction::Restart => {
                    control_systemd_service(action)
                }
            };
            return res.map_err(|e| ElevationError::Failed(format!("{e:#}")));
        }
        let exe = launcher_executable()
            .map_err(|e| ElevationError::Failed(format!("{e:#}")))?;
        let (prog, args) = service_action_command(action, &exe, config_path, control_sock, true);
        run_elevated_typed(&prog, &args, elevation, true)
    }
}
/// Installs the OS background daemon (Linux systemd, macOS launchd, or *BSD rc.d).
pub fn install_systemd_service(
    config_path: &Path,
    control_sock: &Path,
    explicit_exe: Option<&Path>,
    explicit_uid: Option<u32>,
    explicit_gid: Option<u32>,
    start_now: bool,
) -> Result<()> {
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
    )))]
    {
        let _ = (
            config_path,
            control_sock,
            explicit_exe,
            explicit_uid,
            explicit_gid,
            start_now,
        );
        bail!("background service install is not yet implemented on this OS");
    }
    #[cfg(any(target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    {
        use std::os::unix::fs::PermissionsExt;

        let exe = match explicit_exe {
            Some(p) => p.to_path_buf(),
            None => std::env::current_exe().context("locating p2p-vpn executable")?,
        };
        let (uid, gid) = resolve_socket_owner(explicit_uid, explicit_gid);
        if !is_root() {
            let (prog, args) = service_action_command(
                ServiceAction::Install,
                &exe,
                config_path,
                control_sock,
                start_now,
            );
            return run_elevated(&prog, &args, Elevation::Pkexec);
        }

        #[cfg(target_os = "freebsd")]
        {
            let script = render_freebsd_rc_script(&exe, config_path, control_sock, uid, gid);
            if let Some(dir) = Path::new(FREEBSD_RC_SCRIPT_PATH).parent() {
                std::fs::create_dir_all(dir)
                    .with_context(|| format!("creating {}", dir.display()))?;
            }
            std::fs::write(FREEBSD_RC_SCRIPT_PATH, &script)
                .with_context(|| format!("writing {FREEBSD_RC_SCRIPT_PATH}"))?;
            std::fs::set_permissions(
                FREEBSD_RC_SCRIPT_PATH,
                std::fs::Permissions::from_mode(0o755),
            )
            .with_context(|| format!("chmod {FREEBSD_RC_SCRIPT_PATH}"))?;
            run_cmd(
                Command::new("/usr/sbin/sysrc").arg(format!("{BSD_RC_SERVICE_NAME}_enable=YES")),
                "sysrc enable",
            )?;
            if start_now {
                control_systemd_service(ServiceAction::Restart)?;
            }
        }
        #[cfg(target_os = "openbsd")]
        {
            let script = render_openbsd_rc_script(&exe, config_path, control_sock, uid, gid);
            std::fs::write(OPENBSD_RC_SCRIPT_PATH, &script)
                .with_context(|| format!("writing {OPENBSD_RC_SCRIPT_PATH}"))?;
            std::fs::set_permissions(
                OPENBSD_RC_SCRIPT_PATH,
                std::fs::Permissions::from_mode(0o755),
            )
            .with_context(|| format!("chmod {OPENBSD_RC_SCRIPT_PATH}"))?;
            run_cmd(
                Command::new("/usr/sbin/rcctl").args(["enable", BSD_RC_SERVICE_NAME]),
                "rcctl enable",
            )?;
            if start_now {
                control_systemd_service(ServiceAction::Restart)?;
            }
        }
        #[cfg(target_os = "netbsd")]
        {
            let script = render_netbsd_rc_script(&exe, config_path, control_sock, uid, gid);
            std::fs::write(NETBSD_RC_SCRIPT_PATH, &script)
                .with_context(|| format!("writing {NETBSD_RC_SCRIPT_PATH}"))?;
            std::fs::set_permissions(
                NETBSD_RC_SCRIPT_PATH,
                std::fs::Permissions::from_mode(0o755),
            )
            .with_context(|| format!("chmod {NETBSD_RC_SCRIPT_PATH}"))?;
            if let Some(dir) = Path::new(NETBSD_RC_CONF_PATH).parent() {
                std::fs::create_dir_all(dir)
                    .with_context(|| format!("creating {}", dir.display()))?;
            }
            std::fs::write(NETBSD_RC_CONF_PATH, format!("{BSD_RC_SERVICE_NAME}=YES\n"))
                .with_context(|| format!("writing {NETBSD_RC_CONF_PATH}"))?;
            if start_now {
                control_systemd_service(ServiceAction::Restart)?;
            }
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let exe = match explicit_exe {
            Some(p) => p.to_path_buf(),
            None => std::env::current_exe().context("locating p2p-vpn executable")?,
        };
        let (uid, gid) = resolve_socket_owner(explicit_uid, explicit_gid);
        if !is_root() {
            let (prog, mut args) =
                service_action_command(ServiceAction::Install, &exe, config_path, control_sock, start_now);
            if let (Some(u), Some(g)) = (uid, gid)
                && !args.iter().any(|a| a == "--uid")
            {
                args.push("--uid".into());
                args.push(u.to_string().into());
                args.push("--gid".into());
                args.push(g.to_string().into());
            }
            let mut shell_cmd = shell_quote(&prog.to_string_lossy());
            for a in &args {
                shell_cmd.push(' ');
                shell_cmd.push_str(&shell_quote(&a.to_string_lossy()));
            }
            let escaped = shell_cmd.replace('\\', "\\\\").replace('"', "\\\"");
            let script = format!("do shell script \"{escaped}\" with administrator privileges");
            let out = Command::new("/usr/bin/osascript")
                .args(["-e", &script])
                .output()
                .context("running osascript")?;
            if !out.status.success() {
                return Err(format_cmd_error(&out, "osascript"));
            }
            return Ok(());
        }
        let plist = render_launchd_daemon_plist(&exe, config_path, control_sock, uid, gid);
        std::fs::write(LAUNCHD_DAEMON_PLIST_PATH, &plist)
            .with_context(|| format!("writing {LAUNCHD_DAEMON_PLIST_PATH}"))?;
        if start_now {
            let target = format!("system/{LAUNCHD_DAEMON_LABEL}");
            let _ = Command::new("/bin/launchctl")
                .args(["bootout", &target])
                .output();
            run_cmd(
                Command::new("/bin/launchctl").args(["bootstrap", "system", LAUNCHD_DAEMON_PLIST_PATH]),
                "launchctl bootstrap",
            )?;
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let exe = match explicit_exe {
            Some(p) => p.to_path_buf(),
            None => launcher_executable()?,
        };
        let (uid, gid) = resolve_socket_owner(explicit_uid, explicit_gid);
        if !is_root() {
            let (prog, args) =
                service_action_command(ServiceAction::Install, &exe, config_path, control_sock, start_now);
            return run_elevated(&prog, &args, Elevation::Pkexec);
        }
        use std::os::unix::fs::MetadataExt;
        let config_uid = std::fs::metadata(config_path)
            .with_context(|| format!("checking owner of {}", config_path.display()))?
            .uid();
        if config_uid != 0 && Some(config_uid) != uid {
            bail!(
                "install the service as the owner of {} (uid {config_uid})",
                config_path.display()
            );
        }
        validate_systemd_socket_path(config_path, control_sock, config_uid)?;
        let unit = render_systemd_unit(&exe, config_path, control_sock, config_uid, uid, gid);
        let runtime_only = match std::fs::write(SYSTEMD_UNIT_PATH, &unit) {
            Ok(()) => false,
            Err(e)
                if e.kind() == std::io::ErrorKind::ReadOnlyFilesystem
                    || e.raw_os_error() == Some(30) =>
            {
                // NixOS and immutable distros mount `/etc/systemd/system` read-only;
                // install a runtime unit in `/run/systemd/system` instead.
                std::fs::write(SYSTEMD_RUNTIME_UNIT_PATH, &unit)
                    .with_context(|| format!("writing {SYSTEMD_RUNTIME_UNIT_PATH}"))?;
                true
            }
            Err(e) => return Err(e).with_context(|| format!("writing {SYSTEMD_UNIT_PATH}")),
        };
        run_cmd(
            Command::new("systemctl").arg("daemon-reload"),
            "systemctl daemon-reload",
        )?;
        let mut enable = Command::new("systemctl");
        enable.arg("enable");
        if runtime_only {
            enable.arg("--runtime");
        }
        enable.arg(SYSTEMD_UNIT_NAME);
        run_cmd(&mut enable, "systemctl enable")?;
        if start_now {
            // `enable --now` leaves an already running instance on the old unit.
            control_systemd_service(ServiceAction::Restart)?;
        }
        Ok(())
    }
}

/// Stops, disables, and removes the OS background service definition.
pub fn uninstall_systemd_service() -> Result<()> {
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
    )))]
    {
        bail!("background service uninstall is not yet implemented on this OS");
    }
    #[cfg(any(target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    {
        if !is_root() {
            let exe = std::env::current_exe().context("locating p2p-vpn executable")?;
            let (prog, args) = service_action_command(
                ServiceAction::Uninstall,
                &exe,
                Path::new(""),
                Path::new(""),
                false,
            );
            return run_elevated(&prog, &args, Elevation::Pkexec);
        }
        #[cfg(target_os = "freebsd")]
        {
            let _ = Command::new("/usr/sbin/service")
                .args([BSD_RC_SERVICE_NAME, "onestop"])
                .output();
            let _ = Command::new("/usr/sbin/sysrc")
                .args(["-x", &format!("{BSD_RC_SERVICE_NAME}_enable")])
                .output();
            if Path::new(FREEBSD_RC_SCRIPT_PATH).exists() {
                std::fs::remove_file(FREEBSD_RC_SCRIPT_PATH)
                    .with_context(|| format!("removing {FREEBSD_RC_SCRIPT_PATH}"))?;
            }
        }
        #[cfg(target_os = "openbsd")]
        {
            let _ = Command::new("/usr/sbin/rcctl")
                .args(["stop", BSD_RC_SERVICE_NAME])
                .output();
            let _ = Command::new("/usr/sbin/rcctl")
                .args(["disable", BSD_RC_SERVICE_NAME])
                .output();
            if Path::new(OPENBSD_RC_SCRIPT_PATH).exists() {
                std::fs::remove_file(OPENBSD_RC_SCRIPT_PATH)
                    .with_context(|| format!("removing {OPENBSD_RC_SCRIPT_PATH}"))?;
            }
        }
        #[cfg(target_os = "netbsd")]
        {
            if Path::new(NETBSD_RC_SCRIPT_PATH).exists() {
                let _ = Command::new(NETBSD_RC_SCRIPT_PATH).arg("onestop").output();
                std::fs::remove_file(NETBSD_RC_SCRIPT_PATH)
                    .with_context(|| format!("removing {NETBSD_RC_SCRIPT_PATH}"))?;
            }
            if Path::new(NETBSD_RC_CONF_PATH).exists() {
                std::fs::remove_file(NETBSD_RC_CONF_PATH)
                    .with_context(|| format!("removing {NETBSD_RC_CONF_PATH}"))?;
            }
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        if !is_root() {
            run_service_action_with(
                ServiceAction::Uninstall,
                Path::new(""),
                Path::new(""),
                Elevation::Pkexec,
            )
            .map_err(anyhow::Error::new)?;
            return Ok(());
        }
        let target = format!("system/{LAUNCHD_DAEMON_LABEL}");
        let _ = Command::new("/bin/launchctl")
            .args(["bootout", &target])
            .output();
        if Path::new(LAUNCHD_DAEMON_PLIST_PATH).exists() {
            std::fs::remove_file(LAUNCHD_DAEMON_PLIST_PATH)
                .with_context(|| format!("removing {LAUNCHD_DAEMON_PLIST_PATH}"))?;
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        if !is_root() {
            let exe = launcher_executable()?;
            let (prog, args) = service_action_command(
                ServiceAction::Uninstall,
                &exe,
                Path::new(""),
                Path::new(""),
                false,
            );
            return run_elevated(&prog, &args, Elevation::Pkexec);
        }
        let _ = Command::new("systemctl")
            .args(["disable", "--now", SYSTEMD_UNIT_NAME])
            .output();
        let _ = Command::new("systemctl")
            .args(["disable", "--runtime", "--now", SYSTEMD_UNIT_NAME])
            .output();
        let _ = Command::new("systemctl")
            .args(["stop", SYSTEMD_UNIT_NAME])
            .output();
        for path in [SYSTEMD_UNIT_PATH, SYSTEMD_RUNTIME_UNIT_PATH] {
            if Path::new(path).exists()
                && let Err(e) = std::fs::remove_file(path)
                && e.kind() != std::io::ErrorKind::ReadOnlyFilesystem
                && e.raw_os_error() != Some(30)
            {
                return Err(e).with_context(|| format!("removing {path}"));
            }
        }
        run_cmd(
            Command::new("systemctl").arg("daemon-reload"),
            "systemctl daemon-reload",
        )?;
        Ok(())
    }
}

/// Runs `start`, `stop`, or `restart` on the OS background service.
pub fn control_systemd_service(action: ServiceAction) -> Result<()> {
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
    )))]
    {
        let _ = action;
        bail!("background service control is not yet implemented on this OS");
    }
    #[cfg(any(target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
    {
        if matches!(action, ServiceAction::Install | ServiceAction::Uninstall) {
            bail!("use install_systemd_service / uninstall_systemd_service");
        }
        let (prog, args) =
            service_action_command(action, Path::new(""), Path::new(""), Path::new(""), false);
        if !is_root() {
            return run_elevated(&prog, &args, Elevation::Pkexec);
        }
        run_cmd(Command::new(&prog).args(&args), &prog.to_string_lossy())
    }
    #[cfg(target_os = "macos")]
    {
        if !is_root() {
            run_service_action_with(action, Path::new(""), Path::new(""), Elevation::Pkexec)
                .map_err(anyhow::Error::new)?;
            return Ok(());
        }
        let (prog, args) =
            service_action_command(action, Path::new(""), Path::new(""), Path::new(""), false);
        run_cmd(Command::new(&prog).args(&args), "launchctl")
    }
    #[cfg(target_os = "linux")]
    {
        let verb = match action {
            ServiceAction::Start => "start",
            ServiceAction::Stop => "stop",
            ServiceAction::Restart => "restart",
            ServiceAction::Install | ServiceAction::Uninstall => {
                bail!("use install_systemd_service / uninstall_systemd_service")
            }
        };
        if !is_root() {
            let (prog, args) =
                service_action_command(action, Path::new(""), Path::new(""), Path::new(""), false);
            return run_elevated(&prog, &args, Elevation::Pkexec);
        }
        run_cmd(
            Command::new("systemctl").args([verb, SYSTEMD_UNIT_NAME]),
            &format!("systemctl {verb}"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_service_can_read_private_config_and_bind_its_own_socket() {
        let unit = render_systemd_unit(
            Path::new("/usr/local/bin/p2p-vpn"),
            Path::new("/home/alice/.config/p2p-vpn/config.toml"),
            Path::new("/run/p2p-vpn/control.sock"),
            1000,
            Some(1000),
            Some(100),
        );
        assert!(unit.contains("User=1000\nGroup=100\n"));
        assert!(unit.contains("RuntimeDirectory=p2p-vpn\nRuntimeDirectoryMode=0700\n"));
        assert!(unit.contains("ExecStart=/usr/local/bin/p2p-vpn up --config /home/alice/.config/p2p-vpn/config.toml --control-sock /run/p2p-vpn/control.sock"));
        assert!(unit.contains("AmbientCapabilities=CAP_NET_ADMIN\n"));
        assert!(unit.contains("CapabilityBoundingSet=CAP_NET_ADMIN\n"));
        assert!(!unit.contains("P2P_VPN_SOCK_UID"));
    }

    #[test]
    fn root_config_keeps_root_identity_and_delegates_only_the_socket() {
        let unit = render_systemd_unit(
            Path::new("/usr/local/bin/p2p-vpn"),
            Path::new("/etc/p2p-vpn/config.toml"),
            Path::new("/run/p2p-vpn/control.sock"),
            0,
            Some(1000),
            Some(100),
        );
        assert!(!unit.contains("User=1000"));
        assert!(unit.contains("RuntimeDirectoryMode=0711"));
        assert!(unit.contains("Environment=P2P_VPN_SOCK_UID=1000"));
        assert!(unit.contains("Environment=P2P_VPN_SOCK_GID=100"));
        assert!(unit.contains("CapabilityBoundingSet=CAP_NET_ADMIN CAP_CHOWN\n"));
    }

    #[test]
    fn custom_socket_outside_runtime_dir_is_preserved() {
        let unit = render_systemd_unit(
            Path::new("/usr/local/bin/p2p-vpn"),
            Path::new("/etc/p2p-vpn/config.toml"),
            Path::new("/run/custom.sock"),
            0,
            None,
            None,
        );
        assert!(unit.contains("--control-sock /run/custom.sock\n"));
        assert!(!unit.contains("RuntimeDirectory="));
        assert!(!unit.contains("CAP_CHOWN"));
    }

    #[test]
    fn elevation_debug_redacts_password() {
        let e = Elevation::SudoPassword("super-secret-pass".into());
        let dbg = format!("{e:?}");
        assert!(!dbg.contains("super-secret-pass"));
        assert!(dbg.contains("redacted"));
    }

    #[test]
    fn format_sudo_command_quotes_paths_with_spaces() {
        let cmd = format_sudo_command(
            ServiceAction::Install,
            Path::new("/tmp/my cfg/config.toml"),
            Path::new("/run/p2p-vpn.sock"),
        );
        assert!(cmd.starts_with("sudo "));
        assert!(cmd.contains("'/tmp/my cfg/config.toml'"));
        assert!(cmd.contains("/run/p2p-vpn.sock"));
        assert_eq!(
            format_sudo_command(ServiceAction::Start, Path::new("/a"), Path::new("/b")),
            "sudo systemctl start p2p-vpn.service"
        );
    }

    #[test]
    fn classifies_pkexec_dismissed_and_missing_agent() {
        assert_eq!(
            classify_pkexec_failure(
                Some(126),
                "Error executing command as another user: Request dismissed"
            ),
            ElevationError::Dismissed
        );
        assert!(matches!(
            classify_pkexec_failure(
                Some(127),
                "Error executing command as another user: No authentication agent found."
            ),
            ElevationError::NoPolkitAgent(_)
        ));
        assert!(matches!(
            classify_pkexec_failure(
                Some(127),
                "Error executing command as another user: Not authorized"
            ),
            ElevationError::NoPolkitAgent(_)
        ));
        assert!(matches!(
            classify_pkexec_failure(Some(1), "Job for p2p-vpn.service failed."),
            ElevationError::Failed(_)
        ));
    }

    #[test]
    fn quotes_paths_with_spaces_in_unit_and_desktop_files() {
        let exe = Path::new("/opt/my vpn/p2p-vpn");
        let desktop = render_desktop_entry(exe);
        assert!(desktop.contains("Exec=\"/opt/my vpn/p2p-vpn\" ui %u"));
        assert!(desktop.contains("MimeType=x-scheme-handler/dpvn;"));

        let autostart = render_autostart_entry(exe);
        assert!(autostart.contains("Exec=\"/opt/my vpn/p2p-vpn\" ui --minimized"));
        assert!(autostart.contains("X-GNOME-Autostart-enabled=true"));
    }

    #[test]
    fn renders_launchd_plists_and_escapes_xml() {
        let daemon = render_launchd_daemon_plist(
            Path::new("/Applications/p2p&vpn.app/Contents/MacOS/p2p-vpn"),
            Path::new("/Users/alice/Library/Application Support/p2p-vpn/config.toml"),
            Path::new("/var/run/p2p-vpn.sock"),
            Some(501),
            Some(20),
        );
        assert!(daemon.contains("<string>io.p2p-vpn.daemon</string>"));
        assert!(daemon.contains("p2p&amp;vpn.app"));
        assert!(daemon.contains("<string>/var/run/p2p-vpn.sock</string>"));
        assert!(daemon.contains("<key>P2P_VPN_SOCK_UID</key>"));
        assert!(daemon.contains("<string>501</string>"));

        let agent = render_launchd_agent_plist(Path::new("/usr/local/bin/p2p-vpn"));
        assert!(agent.contains("<string>io.p2p-vpn.ui</string>"));
        assert!(agent.contains("<string>--minimized</string>"));
    }

    #[test]
    fn formats_windows_registry_commands() {
        let exe = Path::new(r"C:\Program Files\p2p-vpn\p2p-vpn.exe");
        assert_eq!(
            format_windows_uri_command(exe),
            r#""C:\Program Files\p2p-vpn\p2p-vpn.exe" ui "%1""#
        );
        assert_eq!(
            format_windows_autostart_command(exe),
            r#""C:\Program Files\p2p-vpn\p2p-vpn.exe" ui --minimized"#
        );
    }

    #[test]
    fn renders_bsd_rc_scripts_with_quoting_and_socket_owner() {
        let exe = Path::new("/usr/local/bin/p2p-vpn");
        let cfg = Path::new("/home/alice/my cfg/config.toml");
        let sock = Path::new("/var/run/p2p-vpn.sock");

        let freebsd = render_freebsd_rc_script(exe, cfg, sock, Some(1001), Some(1001));
        assert!(freebsd.contains("# PROVIDE: p2p_vpn\n"));
        assert!(freebsd.contains("rcvar=\"p2p_vpn_enable\"\n"));
        assert!(freebsd.contains("/usr/sbin/daemon -f -r -S -T p2p-vpn -P \"${pidfile}\" -- "));
        assert!(freebsd.contains("P2P_VPN_SOCK_UID=1001 P2P_VPN_SOCK_GID=1001"));
        assert!(freebsd.contains("'/home/alice/my cfg/config.toml'"));

        let openbsd = render_openbsd_rc_script(exe, cfg, sock, Some(1000), Some(1000));
        assert!(openbsd.starts_with("#!/bin/ksh\n"));
        assert!(openbsd.contains("rc_bg=YES\n"));
        assert!(openbsd.contains("daemon=\"/usr/local/bin/p2p-vpn\"\n"));
        assert!(openbsd.contains("'/home/alice/my cfg/config.toml'"));
        assert!(openbsd.contains("env P2P_VPN_SOCK_UID=1000 P2P_VPN_SOCK_GID=1000"));
        assert!(openbsd.contains("rc_cmd $1\n"));

        let netbsd = render_netbsd_rc_script(exe, cfg, sock, None, None);
        assert!(netbsd.contains("# PROVIDE: p2p_vpn\n"));
        assert!(netbsd.contains("/usr/bin/nohup /usr/local/bin/p2p-vpn up --config '/home/alice/my cfg/config.toml'"));
        assert!(!netbsd.contains("P2P_VPN_SOCK_UID"));
    }

    #[test]
    fn launcher_executable_prefers_env_then_sibling_bin_wrapper() {
        let dir = std::env::temp_dir().join(format!(
            "p2p-vpn-launcher-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let libexec = dir.join("libexec");
        let bin = dir.join("bin");
        std::fs::create_dir_all(&libexec).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let raw_elf = libexec.join("p2p-vpn");
        let wrapper = bin.join("p2p-vpn");
        let explicit = dir.join("custom-launcher");
        std::fs::write(&raw_elf, b"").unwrap();
        std::fs::write(&wrapper, b"").unwrap();
        std::fs::write(&explicit, b"").unwrap();

        // Explicit P2P_VPN_LAUNCHER wins when present and valid.
        assert_eq!(
            resolve_launcher_executable(Some(explicit.clone()), raw_elf.clone()),
            explicit
        );
        // When sudo/pkexec strips env, libexec/p2p-vpn resolves sibling bin/p2p-vpn.
        assert_eq!(resolve_launcher_executable(None, raw_elf.clone()), wrapper);
        // Non-libexec binaries stay untouched.
        assert_eq!(resolve_launcher_executable(None, explicit.clone()), explicit);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_direct_run_socket_for_non_root_systemd_service() {
        let cfg = Path::new("/home/alice/.config/p2p-vpn/config.toml");
        assert!(validate_systemd_socket_path(cfg, Path::new("/run/p2p-vpn.sock"), 1000).is_err());
        assert!(
            validate_systemd_socket_path(cfg, Path::new("/run/p2p-vpn/control.sock"), 1000).is_ok()
        );
        assert!(validate_systemd_socket_path(cfg, Path::new("/tmp/p2p-vpn.sock"), 1000).is_ok());
        assert!(
            validate_systemd_socket_path(
                Path::new("/etc/p2p-vpn/config.toml"),
                Path::new("/run/p2p-vpn.sock"),
                0,
            )
            .is_ok()
        );
    }
}

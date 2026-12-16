{
  lib,
  dockerTools,
  writeShellScript,
  p2p-vpn,
}:
let
  vpn = lib.getExe p2p-vpn;
  stateDir = "/var/lib/p2p-vpn";
  entrypoint = writeShellScript "p2p-vpn-entrypoint" ''
    set -eu
    umask 077
    if (( $# )); then
      exec ${vpn} "$@"
    fi

    args=(provision --config "$P2P_VPN_CONFIG")
    case "''${P2P_VPN_INIT:-0}" in
      1) args+=(--init) ;;
      0) ;;
      *) echo 'P2P_VPN_INIT must be 0 or 1' >&2; exit 2 ;;
    esac

    # Only paths cross the process boundary. The CLI reads mounted files itself.
    add_file() {
      case "$2" in
        "") ;;
        /*) args+=("$1" "$2") ;;
        *) echo "$1 requires an absolute path" >&2; exit 2 ;;
      esac
    }
    add_file --invite-file "''${P2P_VPN_INVITE_FILE:-}"
    add_file --config-file "''${P2P_VPN_CONFIG_FILE:-}"
    add_file --settings "''${P2P_VPN_SETTINGS_FILE:-}"
    if [[ -n ''${P2P_VPN_PROFILE:-} ]]; then
      args+=(--profile "$P2P_VPN_PROFILE")
    fi

    ${vpn} "''${args[@]}"
    exec ${vpn} up --config "$P2P_VPN_CONFIG" --control-sock "$P2P_VPN_SOCK"
  '';
in
dockerTools.buildLayeredImage {
  name = "p2p-vpn";
  tag = "latest";
  contents = [
    p2p-vpn
    dockerTools.caCertificates
    dockerTools.fakeNss
  ];
  extraCommands = ''
    mkdir -p run
    mkdir -p -m 0700 .${stateDir}
  '';
  config = {
    Entrypoint = [ "${entrypoint}" ];
    Env = [
      "PATH=/bin"
      "P2P_VPN_CONFIG=${stateDir}/config.toml"
      "P2P_VPN_SOCK=/run/p2p-vpn.sock"
    ];
    Volumes.${stateDir} = { };
  };
}

{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (lib) mkOption types;
  cfg = config.services.p2p-vpn;
  vpn = import ./profiles.nix { inherit lib pkgs; };
  ports = lib.mapAttrsToList (_: profile: profile.settings.discovery.bind_port or null) (
    lib.filterAttrs (_: profile: profile.openFirewall) cfg.profiles
  );
  service =
    name: profile:
    let
      path = vpn.configPath "/var/lib/p2p-vpn" name;
      owner = lib.escapeShellArg profile.socketUser;
      caps = [
        "CAP_NET_ADMIN"
        "CAP_NET_BIND_SERVICE"
      ]
      ++ lib.optional (profile.socketUser != null) "CAP_CHOWN";
    in
    lib.nameValuePair (vpn.serviceName name) {
      description = "p2p-vpn network ${name}";
      wants = [ "network-online.target" ];
      after = [ "network-online.target" ];
      wantedBy = lib.optional profile.autoStart "multi-user.target";
      path = [ pkgs.iproute2 ];
      preStart = vpn.provision cfg.package name profile path;
      script =
        lib.optionalString (profile.socketUser != null) ''
          P2P_VPN_SOCK_UID=$(${pkgs.coreutils}/bin/id -u -- ${owner})
          P2P_VPN_SOCK_GID=$(${pkgs.coreutils}/bin/id -g -- ${owner})
          export P2P_VPN_SOCK_UID P2P_VPN_SOCK_GID
        ''
        + ''
          exec ${cfg.package}/bin/p2p-vpn up --config ${path} --control-sock ${vpn.socketPath name}
        '';
      serviceConfig = {
        StateDirectory = "p2p-vpn";
        StateDirectoryMode = "0700";
        UMask = "0077";
        CapabilityBoundingSet = caps;
        AmbientCapabilities = caps;
        NoNewPrivileges = true;
        ProtectSystem = "full";
        Restart = "on-failure";
        RestartSec = 3;
      };
    };
in
{
  options.services.p2p-vpn = {
    enable = lib.mkEnableOption "p2p-vpn system daemons";
  }
  // vpn.options {
    autoStart = mkOption {
      type = types.bool;
      default = true;
      description = "Start the daemon at boot. Otherwise start its systemd unit manually.";
    };
    socketUser = mkOption {
      type = types.nullOr types.nonEmptyStr;
      default = null;
      example = "alice";
      description = ''
        Owner of the mode 0600 control socket. Defaults to root. This user can
        access invites and change live peer and firewall policy without sudo.
      '';
    };
    openFirewall = mkOption {
      type = types.bool;
      default = false;
      description = "Open the UDP port specified by settings.discovery.bind_port in the host firewall.";
    };
  };

  config = lib.mkIf cfg.enable {
    assertions = vpn.assertions cfg.profiles ++ [
      {
        assertion = cfg.profiles != { };
        message = "Define at least one services.p2p-vpn.profiles entry.";
      }
      {
        assertion = lib.all (port: types.port.check port && port > 0) ports;
        message = "p2p-vpn: openFirewall requires a fixed settings.discovery.bind_port (1-65535).";
      }
    ];
    environment.systemPackages = [ cfg.package ];
    networking.firewall.allowedUDPPorts = lib.filter types.port.check ports;
    systemd.services = lib.mapAttrs' service cfg.profiles;
  };
}

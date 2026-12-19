{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (lib) mkOption types;
  cfg = config.programs.p2p-vpn;
  vpn = import ./profiles.nix { inherit lib pkgs; };
  dir = "${config.xdg.configHome}/p2p-vpn";
  provision =
    name: profile: "run ${vpn.provision cfg.package name profile (vpn.configPath dir name)}";
  uiFile = vpn.toml.generate "p2p-vpn-ui.toml" cfg.uiSettings;
  # For the default profile, omit --control-sock so the tray auto-discovers
  # both desktop-installed services (/run/p2p-vpn/control.sock) and NixOS
  # services (/run/p2p-vpn.sock) instead of pinning /run/p2p-vpn.sock.
  trayArgs =
    vpn.profileArgs cfg.trayProfile
    ++ [
      "ui"
      "--minimized"
    ]
    ++ lib.optionals (cfg.trayProfile != "default") [
      "--control-sock"
      (vpn.socketPath cfg.trayProfile)
    ];
  preference =
    type: description:
    mkOption {
      type = types.nullOr type;
      default = null;
      inherit description;
    };
in
{
  options.programs.p2p-vpn = {
    enable = lib.mkEnableOption "p2p-vpn desktop and command-line clients";
    trayAutostart = mkOption {
      type = types.bool;
      default = false;
      description = "Start the minimized desktop client at login via XDG autostart.";
    };
    trayProfile = mkOption {
      type = vpn.profileName;
      default = "default";
      description = ''
        Profile for the tray client. To use a NixOS daemon, set its socketUser
        to this user and select its name here. No local profile is required.
      '';
    };
    uiSettings = mkOption {
      type = types.submodule {
        options = {
          lang = preference (types.enum [
            "en"
            "ru"
            "uk"
            "de"
            "es"
            "fr"
            "zh"
          ]) "Interface language.";
          theme = preference (types.enum [
            "system"
            "obsidian"
            "nord"
            "mocha"
            "high_contrast"
            "daylight"
            "latte"
            "evergreen"
            "sakura"
            "nightwave"
            "business"
          ]) "Color theme.";
          accent = preference (types.enum [
            "auto"
            "blue"
            "violet"
            "green"
            "orange"
            "pink"
            "teal"
          ]) "Accent color.";
          zoom = preference types.number "Interface zoom factor (0.85 to 1.6).";
          connection_effects = preference types.bool "Animate the emblem on connection in Sakura and Nightwave.";
          notify_peer_events = preference types.bool "Notify when peers connect or disconnect.";
          close_to_tray = preference types.bool "Hide the window in the tray when closed.";
        };
      };
      default = { };
      apply = lib.filterAttrs (_: value: value != null);
      description = ''
        When nonempty, replace ui.toml on activation. The client can still
        save preferences between activations.
      '';
    };
  }
  // vpn.options { };

  config = lib.mkIf cfg.enable {
    assertions = vpn.assertions cfg.profiles;
    home.packages = [ cfg.package ];
    home.activation.p2pVpn = lib.mkIf (cfg.profiles != { } || cfg.uiSettings != { }) (
      lib.hm.dag.entryAfter [ "writeBoundary" "linkGeneration" ] ''
        (
          umask 077
          ${lib.concatStringsSep "\n" (lib.mapAttrsToList provision cfg.profiles)}
          ${lib.optionalString (cfg.uiSettings != { }) ''
            run ${pkgs.coreutils}/bin/install -Dm600 ${uiFile} ${lib.escapeShellArg "${dir}/ui.toml"}
          ''}
        )
      ''
    );
    xdg.configFile."autostart/p2p-vpn-tray.desktop" = lib.mkIf cfg.trayAutostart {
      text = ''
        [Desktop Entry]
        Type=Application
        Name=p2p-vpn
        Exec=${cfg.package}/bin/p2p-vpn ${lib.concatStringsSep " " trayArgs}
        Icon=p2p-vpn
        Terminal=false
        X-GNOME-Autostart-enabled=true
      '';
    };
  };
}

{ lib, pkgs }:
let
  inherit (lib) mkOption types;
  toml = pkgs.formats.toml { };
  profileName = types.strMatching "[A-Za-z0-9_-]{1,32}";
  secretFile = types.nullOr (
    types.addCheck types.str (
      file:
      lib.hasPrefix "/" file
      && !builtins.hasContext file
      && !(lib.path.hasPrefix (/. + builtins.storeDir) (/. + file))
    )
  );

  # Check before toml.generate: even an invalid settings file would enter the store.
  public =
    value:
    if builtins.isPath value || lib.isDerivation value then
      false
    else if builtins.isAttrs value then
      lib.all (
        key:
        builtins.match ".*(secret|private_?key|password|token|invite).*" (lib.toLower key) == null
        && public value.${key}
      ) (builtins.attrNames value)
    else if builtins.isList value then
      lib.all public value
    else
      !(builtins.isString value && (lib.hasInfix "dpvn:" value || lib.hasInfix "dpvnhub:" value));
  checkSettings =
    settings:
    lib.throwIfNot
      (
        lib.all (
          key:
          builtins.elem key [
            "network"
            "interface"
            "discovery"
            "security"
            "topology"
            "peers"
          ]
        ) (builtins.attrNames settings)
        && lib.all (
          key:
          builtins.elem key [
            "name"
            "subnet"
            "hostname"
          ]
        ) (builtins.attrNames (settings.network or { }))
        && public settings
      )
      "p2p-vpn: settings must contain only public config sections. Use inviteFile or configFile for secrets."
      settings;

  profileOptions = {
    init = mkOption {
      type = types.bool;
      default = false;
      description = "Create a new network if this profile has no config yet.";
    };
    inviteFile = mkOption {
      type = secretFile;
      default = null;
      example = "/run/secrets/p2p-vpn-invite";
      description = ''
        Absolute path string outside the Nix store containing a private invite.
        Read only on first join. A new invite does not replace an existing identity.
      '';
    };
    configFile = mkOption {
      type = secretFile;
      default = null;
      example = "/run/secrets/p2p-vpn.toml";
      description = ''
        Absolute path string outside the Nix store to a complete private config.
        Replaces the working config, including its identity, on every provision.
        Use a separate config for each node.
      '';
    };
    settings = mkOption {
      type = toml.type;
      default = { };
      apply = checkSettings;
      example = {
        network.hostname = "laptop";
        discovery.bind_port = 42000;
        topology.lazy_connect = true;
        security.require_approval = true;
      };
      description = ''
        Public TOML overrides, reapplied on every provision. Supports network
        (name, subnet, hostname), interface, discovery, security, topology and peers.
        These values are visible in the Nix store. Never include credentials.
      '';
    };
  };
  serviceName = name: "p2p-vpn" + lib.optionalString (name != "default") "-${name}";
  profileArgs = name: lib.optional (name != "default") "--profile=${name}";
in
{
  inherit
    toml
    profileName
    serviceName
    profileArgs
    ;
  socketPath = name: "/run/${serviceName name}.sock";
  configPath =
    dir: name: if name == "default" then "${dir}/config.toml" else "${dir}/profiles/${name}.toml";

  options = extraOptions: {
    package = mkOption {
      type = types.package;
      default = pkgs.callPackage ./package.nix { };
      defaultText = lib.literalExpression "pkgs.callPackage ./package.nix { }";
      description = "The p2p-vpn package to use.";
    };
    profiles = mkOption {
      type = types.attrsOf (types.submodule { options = profileOptions // extraOptions; });
      default = { };
      apply =
        profiles:
        lib.throwIfNot (lib.all profileName.check (
          builtins.attrNames profiles
        )) "p2p-vpn: profile names must match [A-Za-z0-9_-]{1,32}." profiles;
      description = ''
        Networks to provision. The name `default` selects the unprofiled CLI;
        use `--profile NAME` for the others. Choose at most one of init, inviteFile
        and configFile. Without one, the working config must already exist.
      '';
    };
  };

  assertions =
    profiles:
    lib.mapAttrsToList (name: profile: {
      assertion =
        lib.count lib.id [
          profile.init
          (profile.inviteFile != null)
          (profile.configFile != null)
        ] <= 1;
      message = "p2p-vpn: profile ${name} can use only one of init, inviteFile and configFile.";
    }) profiles;

  provision =
    package: name: profile: path:
    lib.escapeShellArgs (
      [ "${package}/bin/p2p-vpn" ]
      ++ profileArgs name
      ++ [
        "provision"
        "--config"
        path
      ]
      ++ lib.optional profile.init "--init"
      ++ lib.optionals (profile.inviteFile != null) [
        "--invite-file"
        profile.inviteFile
      ]
      ++ lib.optionals (profile.configFile != null) [
        "--config-file"
        profile.configFile
      ]
      ++ lib.optionals (profile.settings != { }) [
        "--settings"
        (toml.generate "p2p-vpn-${name}.toml" profile.settings)
      ]
    );
}

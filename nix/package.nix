{
  lib,
  stdenv,
  rustPlatform,
  addDriverRunpath,
  autoPatchelfHook,
  copyDesktopItems,
  makeBinaryWrapper,
  makeDesktopItem,
  patchelf,
  fontconfig,
  iproute2,
  libGL,
  libx11,
  libxcb,
  libxcursor,
  libxext,
  libxfixes,
  libxi,
  libxkbcommon,
  libxrandr,
  libxrender,
  wayland,
  prebuilt ? null,
}:
let
  manifest = (builtins.fromTOML (builtins.readFile ../Cargo.toml)).package;
  fromSource = prebuilt == null;
  build = if fromSource then rustPlatform.buildRustPackage else stdenv.mkDerivation;
  guiLibraries = lib.makeLibraryPath [
    libGL
    libx11
    libxcb
    libxcursor
    libxext
    libxfixes
    libxi
    libxkbcommon
    libxrandr
    libxrender
    wayland
  ];
  sourceAttrs = {
    src = lib.fileset.toSource {
      root = ../.;
      fileset = lib.fileset.unions [
        ../Cargo.toml
        ../Cargo.lock
        ../build.rs
        ../assets
        (lib.fileset.fileFilter (file: file.hasExt "rs") ../src)
      ];
    };
    cargoLock.lockFile = ../Cargo.lock;
  };
  binaryAttrs = {
    dontUnpack = true;
    dontConfigure = true;
    dontBuild = true;
    dontAutoPatchelf = true;
    buildInputs = [ stdenv.cc.cc.lib ];
    installPhase = ''
      runHook preInstall
      install -Dm755 ${prebuilt} "$out/bin/p2p-vpn"
      runHook postInstall
    '';
  };
in
build (
  {
    pname = manifest.name;
    inherit (manifest) version;

    nativeBuildInputs = [
      addDriverRunpath
      copyDesktopItems
      makeBinaryWrapper
      patchelf
    ]
    ++ lib.optional (!fromSource) autoPatchelfHook;

    desktopItems = [
      (makeDesktopItem {
        name = "p2p-vpn";
        desktopName = "p2p-vpn";
        comment = "Decentralized peer-to-peer mesh VPN";
        exec = "p2p-vpn ui %u";
        icon = "p2p-vpn";
        categories = [
          "Network"
          "Utility"
        ];
        mimeTypes = [ "x-scheme-handler/dpvn" ];
      })
    ];

    postInstall = ''
      install -Dm644 ${../assets/p2p-vpn.svg} "$out/share/icons/hicolor/scalable/apps/p2p-vpn.svg"
      mkdir -p "$out/libexec"
      mv "$out/bin/p2p-vpn" "$out/libexec/p2p-vpn"
      makeBinaryWrapper "$out/libexec/p2p-vpn" "$out/bin/p2p-vpn" \
        --set P2P_VPN_LAUNCHER "$out/bin/p2p-vpn" \
        --prefix PATH : "${
          lib.makeBinPath [
            fontconfig
            iproute2
          ]
        }"
    '';

    # Patch the release ELF before adding dlopen paths, after normal RPATH cleanup.
    postFixup =
      lib.optionalString (!fromSource) ''
        autoPatchelf "$out/libexec/p2p-vpn"
      ''
      + ''
        patchelf --add-rpath '${guiLibraries}' "$out/libexec/p2p-vpn"
        addDriverRunpath "$out/libexec/p2p-vpn"
      '';

    meta = {
      inherit (manifest) description;
      mainProgram = "p2p-vpn";
      license = [
        lib.licenses.mit
        lib.licenses.asl20
      ];
      platforms = lib.platforms.linux;
    };
  }
  // (if fromSource then sourceAttrs else binaryAttrs)
)

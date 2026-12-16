{
  description = "p2p-vpn desktop client, mesh daemon and OCI image";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      eachLinux = nixpkgs.lib.genAttrs [
        "x86_64-linux"
        "aarch64-linux"
      ];
    in
    {
      packages = eachLinux (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          p2p-vpn = pkgs.callPackage ./nix/package.nix { };
        in
        {
          inherit p2p-vpn;
          default = p2p-vpn;
          container = pkgs.callPackage ./nix/container.nix { inherit p2p-vpn; };
        }
      );

      apps = eachLinux (system: {
        default = {
          type = "app";
          program = "${self.packages.${system}.default}/bin/p2p-vpn";
          meta.description = self.packages.${system}.default.meta.description;
        };
      });

      nixosModules.default = import ./nix/nixos.nix;
      homeManagerModules.default = import ./nix/home-manager.nix;
    };
}

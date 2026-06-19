{
  description = "nom-gui — a native window for `nix build` (nix-output-monitor, reimagined)";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f system (import nixpkgs { inherit system; }));
    in
    {
      packages = forAll (system: pkgs:
        let
          inherit (pkgs) lib stdenv;

          # Libraries winit + glow load at runtime on Linux (X11 / Wayland / GL).
          linuxRuntimeLibs = with pkgs; [
            libGL
            libxkbcommon
            wayland
            xorg.libX11
            xorg.libXcursor
            xorg.libXi
            xorg.libXrandr
          ];

          nom-gui = pkgs.rustPlatform.buildRustPackage {
            pname = "nom-gui";
            version = "0.1.0";
            src = ./.;
            cargoLock.lockFile = ./Cargo.lock;

            nativeBuildInputs = [ pkgs.pkg-config ]
              ++ lib.optionals stdenv.isLinux [ pkgs.makeWrapper ];

            buildInputs = lib.optionals stdenv.isLinux linuxRuntimeLibs;

            # Make `nix` discoverable at runtime, and on Linux pin the GL/Wayland
            # libraries the windowing stack dlopen()s.
            postInstall = lib.optionalString stdenv.isLinux ''
              wrapProgram $out/bin/nom-gui \
                --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath linuxRuntimeLibs}
            '';

            meta = {
              description = "Native GUI for nix build with split per-job log panes";
              mainProgram = "nom-gui";
              platforms = systems;
            };
          };
        in
        {
          inherit nom-gui;
          default = nom-gui;
        });

      apps = forAll (system: _pkgs: rec {
        nom-gui = {
          type = "app";
          program = "${self.packages.${system}.nom-gui}/bin/nom-gui";
        };
        default = nom-gui;
      });

      devShells = forAll (system: pkgs:
        let inherit (pkgs) lib stdenv; in
        {
          default = pkgs.mkShell {
            packages = [ pkgs.cargo pkgs.rustc pkgs.rust-analyzer pkgs.clippy pkgs.rustfmt pkgs.pkg-config ];
            buildInputs = lib.optionals stdenv.isLinux (with pkgs; [
              libGL libxkbcommon wayland xorg.libX11 xorg.libXcursor xorg.libXi xorg.libXrandr
            ]);
            LD_LIBRARY_PATH = lib.optionalString stdenv.isLinux
              (lib.makeLibraryPath (with pkgs; [
                libGL libxkbcommon wayland xorg.libX11 xorg.libXcursor xorg.libXi xorg.libXrandr
              ]));
          };
        });
    };
}

{
  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs/nixos-unstable";
    utils.url = "github:numtide/flake-utils";
  };

  outputs =
    {
      self,
      nixpkgs,
      utils,
    }:
    utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = import nixpkgs { inherit system; };
        runtimeLibs = with pkgs; [
          openssl
          alsa-lib
          udev
          libxkbcommon
          wayland
          vulkan-loader
          libX11
          libXcursor
          libXi
          libXrandr
          libxcb
        ];
        nativeLibs = with pkgs; [
          pkg-config
          wayland-protocols
        ];
        name = "pebble_client";
        version = "0.1.0";
      in
      {
        defaultPackage = pkgs.rustPlatform.buildRustPackage {
          pname = name;
          version = version;
          src = ./.;
          cargoLock.lockFile = ./Cargo.lock;

          LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;

          nativeBuildInputs = with pkgs; [
            pkg-config
            makeWrapper
          ];

          buildInputs = runtimeLibs ++ nativeLibs;

          # postFixup = ''
          #   wrapProgram $out/bin/$pname --set LD_LIBRARY_PATH $LD_LIBRARY_PATH
          # '';
        };
        devShell =
          with pkgs;
          mkShell {
            nativeBuildInputs = [
              cargo
              rustc
              rustfmt
              pre-commit
              pkg-config
              rustPackages.clippy
              rust-analyzer
              bacon
            ];
            buildInputs = runtimeLibs ++ nativeLibs;
            RUST_SRC_PATH = rustPlatform.rustLibSrc;
            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;
          };
      }
    );
}

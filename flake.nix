{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    naersk.url = "github:nix-community/naersk";
    rust-overlay.url = "github:oxalica/rust-overlay";
  };

  outputs =
    inputs:
    inputs.flake-utils.lib.eachSystem
      [
        "x86_64-linux"
        "aarch64-linux"
      ]
      (
        system:
        let
          overlays = [
            (import inputs.rust-overlay)
          ];
          pkgs = import inputs.nixpkgs {
            inherit system overlays;
            config.allowUnfree = true;
          };

          # ── Toolchain ─────────────────────────────────────────────
          rust = pkgs.rust-bin.nightly.latest.default.override {
            extensions = [
              "llvm-tools-preview"
              "rust-src"
            ];
          };

          # ── Tooling shared ────────────────────────────────────────
          ciTools = with pkgs; [
            just
            statix
            deadnix
            rust
            taplo
            cargo-machete
            cargo-deny
            cargo-audit
            nodejs_24
            pnpm
            cargo-tauri
            # What the desktop webview links against.
            pkg-config
            webkitgtk_4_1
            libsoup_3
            openssl
            editorconfig-checker
            typos
            lychee
            committed
            actionlint
            # The sniffer links against libpcap to read packets.
            libpcap
          ];
          devTools = with pkgs; [
            rust-analyzer
            git-cliff
            gh
            cargo-edit
          ];

          # Builds the sniffer with the same nightly as the dev shell
          # (it needs rustc 1.100).
          naersk = pkgs.callPackage inputs.naersk {
            cargo = rust;
            rustc = rust;
          };
        in
        {
          devShells = {
            # ── Dev Shell (nix develop) ────────────────────────────
            default =
              let
                banner = pkgs.writeShellApplication {
                  name = "project-banner";
                  runtimeInputs = with pkgs; [
                    gum
                    jq
                    git
                    coreutils
                    findutils
                  ];
                  text = ''
                    export CLICOLOR_FORCE=1
                    cd "$(git rev-parse --show-toplevel)"

                    created=$(git log --reverse --format=%as | sed -n 1p)
                    updated=$(git log -1 --format=%cr)
                    commits=$(git rev-list --count HEAD)
                    nixpkgs=$(date -d @"$(jq -r .nodes.nixpkgs.locked.lastModified flake.lock)" +%F)

                    title=$(gum style --foreground 111 --bold 'hdv')
                    desc=$(gum style --foreground 244 --italic "Personal Dofus HDV price tracker.")
                    keys=$(gum style --foreground 80 --align right --padding "0 2 0 0" \
                      created updated commits nixpkgs)
                    vals=$(gum style --foreground 255 \
                      "$created" "$updated" "$commits" "$nixpkgs")

                    header=$(gum join --vertical --align center "$title" "" "$desc")

                    body=$(gum join --vertical --align center \
                      "$header" "" "$(gum join --horizontal "$keys" "$vals")")

                    gum style --border double --border-foreground 111 \
                      --margin "1 2" --padding "1 4" "$body"
                  '';
                };
              in
              pkgs.mkShell {
                PROJECT_BANNER = pkgs.lib.getExe banner;
                buildInputs = ciTools ++ devTools;
              };

            # ── CI Shell (nix develop .#ci) ────────────────────────
            # Lean: just the toolchain + checks, no editor/claude/shellHook.
            ci = pkgs.mkShell {
              buildInputs = ciTools;
            };

            # ── Android Shell (nix develop .#android) ──────────────
            # The CI tools plus the Android SDK and NDK, a JDK and the arm64 Rust
            # target: what `just apk` builds with. Its own nixpkgs, the only one
            # accepting the Android SDK licence. Versions are the ones the Tauri
            # CLI's Android project asks for.
            android =
              let
                androidPkgs = import inputs.nixpkgs {
                  inherit system overlays;
                  config = {
                    allowUnfree = true;
                    android_sdk.accept_license = true;
                  };
                };
                buildTools = "36.0.0";
                ndk = "29.0.14206865";
                android = androidPkgs.androidenv.composeAndroidPackages {
                  # 36: what Tauri's own Android library and its plugins compile against.
                  platformVersions = [
                    "36"
                    "37.0"
                  ];
                  buildToolsVersions = [ buildTools ];
                  includeNDK = true;
                  ndkVersions = [ ndk ];
                };
                sdk = "${android.androidsdk}/libexec/android-sdk";
                rustAndroid = pkgs.rust-bin.nightly.latest.default.override {
                  targets = [ "aarch64-linux-android" ];
                };
              in
              pkgs.mkShell {
                ANDROID_HOME = sdk;
                # GitHub runners set it to their own SDK; Gradle fails when the two differ.
                ANDROID_SDK_ROOT = sdk;
                NDK_HOME = "${sdk}/ndk/${ndk}";
                JAVA_HOME = pkgs.jdk17.home;
                # Gradle's own aapt2 is a generic Linux binary, which NixOS can't run.
                GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${sdk}/build-tools/${buildTools}/aapt2";
                # First, so its `cargo` and `rustc` win over the CI shell's.
                buildInputs = [
                  rustAndroid
                  pkgs.jdk17
                ]
                ++ ciTools;
                # zipalign and apksigner.
                shellHook = ''
                  export PATH="${sdk}/build-tools/${buildTools}:$PATH"
                '';
              };
          };

          # ── Packages (nix build .#sniffer / .#deals) ─────────────
          packages = {
            sniffer = naersk.buildPackage {
              pname = "sniffer";
              src = ./.;
              nativeBuildInputs = [ pkgs.pkg-config ];
              buildInputs = [ pkgs.libpcap ];
              meta.mainProgram = "sniffer";
            };

            # The Tauri app. The first build fails on the fake hash and
            # prints the real one to paste in.
            deals = pkgs.rustPlatform.buildRustPackage (finalAttrs: {
              pname = "hdv-deals";
              inherit (pkgs.lib.importJSON ./apps/web/package.json) version;
              src = ./apps/web;

              cargoRoot = "src-tauri";
              buildAndTestSubdir = finalAttrs.cargoRoot;
              cargoLock.lockFile = ./apps/web/src-tauri/Cargo.lock;

              pnpmDeps = pkgs.fetchPnpmDeps {
                inherit (finalAttrs) pname version src;
                fetcherVersion = 5;
                hash = pkgs.lib.fakeHash;
              };

              nativeBuildInputs = [
                pkgs.cargo-tauri.hook
                pkgs.nodejs_24
                pkgs.pnpm
                pkgs.pnpmConfigHook
                pkgs.pkg-config
                pkgs.wrapGAppsHook4
              ];
              buildInputs = [
                pkgs.glib-networking # TLS for the Supabase calls
                pkgs.openssl
                pkgs.webkitgtk_4_1
              ];

              meta.mainProgram = "web-tauri";
            });
          };
        }
      )
    // {
      # Installs the sniffer behind a wrapper holding CAP_NET_RAW, so it
      # captures without sudo, and the deals app.
      nixosModules.default =
        {
          config,
          lib,
          pkgs,
          ...
        }:
        let
          cfg = config.programs.hdv;
          hdvPkgs = inputs.self.packages.${pkgs.stdenv.hostPlatform.system};
        in
        {
          options.programs.hdv = {
            sniffer = {
              enable = lib.mkEnableOption "the HDV sniffer, allowed to capture without root";
              package = lib.mkOption {
                type = lib.types.package;
                default = hdvPkgs.sniffer;
                description = "The sniffer package.";
              };
            };
            deals = {
              enable = lib.mkEnableOption "the HDV deals desktop app";
              package = lib.mkOption {
                type = lib.types.package;
                default = hdvPkgs.deals;
                description = "The deals app package.";
              };
            };
          };

          config = lib.mkMerge [
            (lib.mkIf cfg.sniffer.enable {
              # /run/wrappers/bin/sniffer: runs as the caller, with the one
              # capability libpcap needs to open an AF_PACKET socket.
              security.wrappers.sniffer = {
                source = lib.getExe cfg.sniffer.package;
                owner = "root";
                group = "root";
                capabilities = "cap_net_raw+ep";
              };
            })
            (lib.mkIf cfg.deals.enable {
              environment.systemPackages = [ cfg.deals.package ];
            })
          ];
        };

      # Writes ~/.config/sniffer/config.toml.
      homeModules.default =
        {
          config,
          lib,
          pkgs,
          ...
        }:
        let
          cfg = config.programs.hdv.sniffer;
          toml = pkgs.formats.toml { };
        in
        {
          options.programs.hdv.sniffer.settings = lib.mkOption {
            inherit (toml) type;
            default = { };
            description = "sniffer's config.toml; see apps/sniffer/config.example.toml.";
          };

          config = lib.mkIf (cfg.settings != { }) {
            xdg.configFile."sniffer/config.toml".source = toml.generate "sniffer-config.toml" cfg.settings;
          };
        };
    };
}

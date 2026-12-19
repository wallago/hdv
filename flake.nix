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
          # Runtime tools for the live UI scanner.
          devTools = with pkgs; [
            rust-analyzer
            git-cliff
            gh
            cargo-edit
            grim
            tesseract
            wlrctl
            zellij
          ];

          # Builds the Rust binaries with the same nightly as the dev shell
          # (it needs rustc 1.100).
          naersk' = pkgs.callPackage inputs.naersk {
            cargo = rust;
            rustc = rust;
          };

          # ── Build helper ──────────────────────────────────────────
          buildSniffer =
            { release }:
            pkgs.callPackage ./nix/hdv-sniffer.nix {
              inherit naersk' release;
              src = ./.;
            };

          buildScanner =
            { release }:
            pkgs.callPackage ./nix/hdv-scan.nix {
              inherit naersk' release;
              src = ./.;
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

          # ── Packages ──────────────────────────────────────────
          packages = {
            hdv-sniffer = buildSniffer { release = true; };
            hdv-sniffer-debug = buildSniffer { release = false; };
            hdv-scan = buildScanner { release = true; };
            hdv-scan-debug = buildScanner { release = false; };
            deals = pkgs.callPackage ./nix/deals.nix { src = ./apps/web; };
          };

          # ── Checks (nix flake check) ─────────────────────────────
          checks.hdv-sniffer = inputs.self.packages.${system}.hdv-sniffer-debug;
          checks.hdv-scan = inputs.self.packages.${system}.hdv-scan-debug;
          # Fails when pnpm-lock.yaml changes without the hash in nix/deals.nix.
          checks.deals-pnpm-deps = inputs.self.packages.${system}.deals.pnpmDeps;
        }
      )
    // {
      nixosModules.default = import ./nix/nixos-module.nix inputs.self;
      homeModules.default = import ./nix/hm-module.nix inputs.self;
    };
}

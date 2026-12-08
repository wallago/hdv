# The Tauri app. When pnpm-lock.yaml changes, set `hash` to lib.fakeHash and
# paste in the one the build prints.
{
  lib,
  rustPlatform,
  fetchPnpmDeps,
  cargo-tauri,
  nodejs_24,
  pnpm,
  pnpmConfigHook,
  pkg-config,
  wrapGAppsHook4,
  glib-networking,
  openssl,
  webkitgtk_4_1,
  src,
}:
rustPlatform.buildRustPackage (finalAttrs: {
  pname = "hdv-deals";
  inherit (lib.importJSON (src + "/package.json")) version;
  inherit src;

  cargoRoot = "src-tauri";
  buildAndTestSubdir = finalAttrs.cargoRoot;
  cargoLock.lockFile = src + "/src-tauri/Cargo.lock";

  pnpmDeps = fetchPnpmDeps {
    inherit (finalAttrs) pname version src;
    fetcherVersion = 5;
    hash = "sha256-HvViKL9Gc+uO7vSgT8DQMWUFuQl1W8LTyPILGkWzUuA=";
  };

  nativeBuildInputs = [
    cargo-tauri.hook
    nodejs_24
    pnpm
    pnpmConfigHook
    pkg-config
    wrapGAppsHook4
  ];
  buildInputs = [
    glib-networking # TLS for the Supabase calls
    openssl
    webkitgtk_4_1
  ];

  meta = {
    description = "Desktop app listing the best HDV deals.";
    license = with lib.licenses; [
      asl20
      mit
    ];
    mainProgram = "web-tauri";
  };
})

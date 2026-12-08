# Installs the sniffer behind a wrapper holding CAP_NET_RAW, so it captures
# without sudo, and the deals app.
self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.hdv;
  hdvPkgs = self.packages.${pkgs.stdenv.hostPlatform.system};
in
{
  options.programs.hdv = {
    sniffer = {
      enable = lib.mkEnableOption "the HDV sniffer, allowed to capture without root";
      package = lib.mkOption {
        type = lib.types.package;
        default = hdvPkgs.hdv;
        description = "The sniffer package (the `hdv` command).";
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
      # /run/wrappers/bin/hdv: runs as the caller, with the one
      # capability libpcap needs to open an AF_PACKET socket.
      security.wrappers.hdv = {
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
}

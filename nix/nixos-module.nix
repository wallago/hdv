# Installs the HDV scanner, sniffer, and deals app when enabled.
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
    session = lib.mkEnableOption "the HDV Zellij session with Draconiros price checks";
    scan = lib.mkEnableOption "the HDV scanner";
    sniffer = lib.mkEnableOption "the HDV sniffer, allowed to capture without root";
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
    (lib.mkIf cfg.session {
      programs.hdv = {
        scan = true;
        sniffer = true;
      };
      environment.systemPackages = [ pkgs.zellij ];
    })
    (lib.mkIf cfg.scan {
      environment.systemPackages = [ hdvPkgs.hdv-scan ];
    })
    (lib.mkIf cfg.sniffer {
      # /run/wrappers/bin/hdv-sniffer: runs as the caller, with the one
      # capability libpcap needs to open an AF_PACKET socket.
      security.wrappers.hdv-sniffer = {
        source = lib.getExe hdvPkgs.hdv-sniffer;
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

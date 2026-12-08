# Writes ~/.config/sniffer/config.toml.
_self:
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
}

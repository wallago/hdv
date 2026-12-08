# Writes ~/.config/hdv/config.toml.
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
    description = "hdv's config.toml; see apps/sniffer/config.example.toml.";
  };

  config = lib.mkIf (cfg.settings != { }) {
    xdg.configFile."hdv/config.toml".source = toml.generate "hdv-config.toml" cfg.settings;
  };
}

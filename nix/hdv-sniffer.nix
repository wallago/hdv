{
  pkgs,
  lib,
  naersk',
  src,
  release ? true,
}:
naersk'.buildPackage {
  name = "hdv-sniffer";
  inherit src release;

  cargoBuildOptions = options: options ++ [
    "--package"
    "hdv"
  ];
  nativeBuildInputs = [ pkgs.pkg-config ];
  buildInputs = [ pkgs.libpcap ];
  meta = {
    description = "Passive Dofus HDV price sniffer.";
    license = with lib.licenses; [
      asl20
      mit
    ];
    mainProgram = "hdv-sniffer";
  };
}

{
  pkgs,
  lib,
  naersk',
  src,
  release ? true,
}:
naersk'.buildPackage {
  pname = "sniffer";
  inherit src release;

  nativeBuildInputs = [ pkgs.pkg-config ];
  buildInputs = [ pkgs.libpcap ];
  meta = {
    description = "Passive Dofus HDV price sniffer.";
    license = with lib.licenses; [
      asl20
      mit
    ];
    mainProgram = "sniffer";
  };
}

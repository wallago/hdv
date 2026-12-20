{
  pkgs,
  lib,
  naersk',
  src,
  release ? true,
}:
naersk'.buildPackage {
  name = "hdv-scan";
  inherit src release;

  cargoBuildOptions = options: options ++ [
    "--package"
    "hdv-scan"
  ];
  nativeBuildInputs = [ pkgs.makeWrapper ];
  postInstall = ''
    wrapProgram "$out/bin/hdv-scan" --prefix PATH : ${lib.makeBinPath [
      pkgs.grim
      pkgs.niri
      pkgs.tesseract
      pkgs.wlrctl
      pkgs.xdotool
    ]}
  '';

  meta = {
    description = "Live Dofus HDV scanner.";
    license = with lib.licenses; [
      asl20
      mit
    ];
    mainProgram = "hdv-scan";
  };
}

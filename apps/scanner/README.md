# scanner

`hdv-scan` discovers categories in the live Dofus HDV sidebar. It captures the
selected Wayland output in memory, selects unchecked category boxes, and scrolls
inside the sidebar.

## Requirements

- Niri with the Wayland virtual pointer protocol enabled.
- `grim` for output capture.
- `wlrctl` on `PATH` for left-clicking category checkboxes.
- Tesseract with the French and English language data (`fra` and `eng`).

## Usage

List the connected outputs:

    just scanner::scan --list-outputs

List the visible Niri window metadata:

    just scanner::scan --list-windows

From the Nix dev shell, open the HDV category panel on an unrotated output,
then run:

    just scanner::scan --output DP-2 --json

The scanner seeks the top, then selects the visibly unchecked categories on
each page before scrolling. It captures a fresh view after each click to
verify that the checkbox is selected. Already-checked boxes and boxes with an
uncertain state are left alone. Selections stay checked after the scan.

The JSON report lists the categories it saw in discovery order and gives the
stop reason. `reached_bottom` requires a confirmed top and bottom and at least
one category in common between consecutive pages. A stalled scrollbar or a
page without overlap ends the scan with a partial report.

Category entries include the recognised name, label and checkbox bounds in
screenshot pixels, checkbox state when readable, and mean OCR confidence.

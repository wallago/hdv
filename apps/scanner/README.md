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

The scanner seeks the top, then clicks the visibly unchecked boxes from one
capture before scrolling and taking the next capture. Already-checked boxes
and boxes with an uncertain state are left alone. Keep the HDV window and
sidebar in place while the scanner clicks the boxes from the current frame.

The JSON report lists the latest observed state of each category in discovery
order. The `selection_attempts` field lists clicks sent successfully. A click
can be confirmed only if a later capture still shows the category. The report
also gives the stop reason. `reached_bottom` requires a confirmed top and bottom and at least
one category in common between consecutive pages. A stalled scrollbar or a
page without overlap ends the scan with a partial report.

Category entries include the recognised name, label and checkbox bounds in
screenshot pixels, checkbox state when readable, and mean OCR confidence.

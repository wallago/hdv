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

Item rows use two Wayland clicks on the same virtual pointer, each held for
50 ms. Add `--single-click` to `--scan-item` to test one click if the second
click might close the details. Use `-vv` to see each press and release. These
logs confirm compositor processing. The game response still requires a
separate check for the price label on the left.

Open the game and its HDV list. Run `hdv-session` and press Enter in Zellij.
For the scanner alone run `hdv-scan --output auto --scan-item --top`.
Niri focuses the game before capture and the scanner checks focus before input.
If focus changes, return to the launcher and restart the scan. For multiple
clients, find the game ID with `hdv-scan --list-windows` and use, for example,
`hdv-session --window-id 42`. An explicit ID overrides app detection.

List the connected outputs:

    just scanner::scan --list-outputs

List the visible Niri window metadata:

    just scanner::scan --list-windows

Open the HDV on the named Wayland output. Choose one scan mode:

    just scanner::scan --output DP-2 --check-categories -v
    just scanner::scan --output DP-2 --scan-item -v

Both modes start at the current position. Add `--top` to rewind the
selected list before scanning:

    just scanner::scan --output DP-2 --scan-item --top -v

The category scan clicks visibly unchecked boxes in a batch and verifies
their state before scrolling. It retries visibly unchecked boxes once.
The text summary lists discovered categories and the stop reason. Use
`-v` to see each page, selection, and verification.

The item scan visits fully visible cards and skips items already visited.
It checks for movement after scrolling to detect the end. When a chart
button is present, the scanner opens the chart, confirms its title,
closes it, and checks that the HDV is visible before continuing. The
text summary lists each item, its category, and whether its chart was
visited.

# scanner

`hdv-scan` discovers categories in the live Dofus HDV sidebar. It captures the
selected Wayland output in memory, selects unchecked category boxes, and scrolls
inside the sidebar.

## Requirements

- Niri with the Wayland virtual pointer protocol enabled.
- `grim` for output capture.
- `wlrctl` for native Wayland windows or `xdotool` for fullscreen rootful Xwayland.
- Tesseract with French and English language data (`fra` and `eng`).

## Usage

Open the HDV results and run `hdv-scan --scan-item` or press Enter in
`hdv-session`. Switch to the game within five seconds of the prompt.
The scanner reads the focused window and output, then checks focus before
input. Optional `--window-id` and `--output` filters only restrict selection.

For Dofus inside fullscreen Xwayland, use the capture resolution and scale
1.0. The scanner detects the X display, checks cursor placement and holds
the left button for 500 ms. The standalone command leaves focus alone.
The session launcher returns to Ghostty when the scan ends.

List the connected outputs:

    just scanner::scan --list-outputs

List the visible Niri window metadata:

    just scanner::scan --list-windows

Open the HDV. Choose one scan mode:

    just scanner::scan --check-categories -v
    just scanner::scan --scan-item -v

Both modes start at the current position. Add `--top` to rewind the
selected list before scanning:

    just scanner::scan --scan-item --top -v

The category scan clicks visibly unchecked boxes in a batch and verifies
their state before scrolling. It retries visibly unchecked boxes once.
The text summary lists discovered categories and the stop reason. Use
`-v` to see each page, selection, and verification.

The first confirmed chart button anchors the left panel's average price row.
Later items reuse the label pixels and search that row for a graph immediately
after the gold kama symbol. The graph can move horizontally with the price.
If the price strip is unchanged, the icon is missing, or the chart fails
to open, the scanner waits 250 ms and reads the price again with OCR on a
fresh capture. It retries only with a verified icon. A missing chart is
skipped while the HDV remains visible. The session can still sync captured
lots after the scan completes. Losing focus or failing to close an open chart
still stops the scan.

The item scan visits fully visible cards and skips items already visited.
It checks for movement after scrolling to detect the end. When a chart
button is present, the scanner opens the chart, confirms its title,
closes it, and checks that the HDV is visible before continuing. The
text summary lists each item, its category, and whether its chart was
visited.

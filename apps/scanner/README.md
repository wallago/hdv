# scanner

`hdv-scan` discovers categories in the live Dofus HDV sidebar. It captures the
selected Wayland output in memory, selects unchecked category boxes, and scrolls
inside the sidebar.

## Requirements

- Niri with the Wayland virtual pointer protocol enabled.
- `grim` for output capture.
- `wlrctl` on `PATH` for controls and default item clicks.
- `xdotool` for `--x11-move` or `--x11-click` inside rootful Xwayland.
- Tesseract with the French and English language data (`fra` and `eng`).

## Usage

The scanner targets the center of the row, waits 350 ms, checks focus and runs
`wlrctl pointer click left` once. Use `-vv` to see the command and exit status.
For fullscreen rootful Xwayland at the capture resolution, use `--x11-move`
to move through Wayland and click with wlrctl. For item rows, xdotool only
reads the X display dimensions and cursor. When the measured position matches
Niri's scaled-down coordinates, the scanner retries the Wayland move once
using logical dimensions. It cancels the click if the cursor is more than
two pixels off. The separate `--x11-click` option still uses xdotool for both
movement and button events and requires an exact match. For each item it runs
separate xdotool commands to press and release button 1 with a 500 ms hold.

Use `--manual-focus` to switch to Dofus yourself within 15 seconds of the prompt.
The scanner checks the selected window and workspace as usual. It sends no
Niri focus actions, including on exit. Omit this option for automatic focus.

To test two rows, run `hdv-scan --output auto --scan-item --probe-item -vv`.
Keep the mouse still. The probe clicks two distinct visible items.
For each it hovers for five seconds and rechecks the item name before clicking.
A changed or unreadable name cancels the click. On rootful Xwayland the probe
logs the requested point and the X cursor position when xdotool is available.
It left-clicks once, waits two seconds and checks the panel. The probe logs
how many pixels in the OCR area changed in brightness by at least 24 out of
255. Background animations can also change this count. It looks up the second item again by name. If that name
is unreadable, it tries another item seen in both captures below the first
row. Use `-vv` to compare both row lists. Without a match it stops after
one click. It skips title clicks, charts and scrolling. The final count reports visible
price labels only. A missing label makes the probe exit with an error.
The scanner checks the price label on the left to confirm the detail panel.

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

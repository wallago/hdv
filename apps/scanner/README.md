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
the left button for 80 ms by default. The standalone command leaves focus alone.
The session launcher returns to Ghostty when the scan ends.

By default, `hdv-session` rewinds the item list to the top. To scan from the
current scroll position instead, run `hdv-session --no-top`. It also works
with `--direct` or `--resume`.

### Timing and scrolling

Both commands load `~/.config/hdv-scan/config.toml` (or the equivalent under
`$XDG_CONFIG_HOME`) each time scanning starts. Copy the settings you want
from [config.example.toml](config.example.toml). Missing fields use the defaults.
For a standalone run, `--config PATH` overrides the file location.

- Times accept 1–5000 ms. If clicks highlight rows without opening them,
  increase `hold_ms` first. It applies to Xwayland. Native Wayland uses
  a single wlrctl click. Increase `refresh_ms` if chart recognition retries often.
- Wheel distances accept 1–24 notches. Keep at least one full item in common
  between pages. Large steps can skip rows. Increase `scroll_wait_ms` if
  the list is still moving or the scanner stops early.
- To restore the original waits, set `item_settle_ms = 350`, `hold_ms = 500`,
  `chart_settle_ms = 80`, `refresh_ms = 100` and `scroll_wait_ms = 300`.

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
skipped while the HDV remains visible. Losing focus or failing to close an open chart
still stops the scan.

The item scan visits fully visible cards and skips items already visited.
It checks for movement after scrolling to detect the end. When a chart
button is present, the scanner opens the chart, confirms its title,
closes it, and checks that the HDV is visible before continuing. The
text summary lists each item, its category, and whether its chart was
visited.

### Live synchronization waves

During `hdv-session`, the sniffer journals captured records in waves and
uploads them to Supabase while the scanner continues visiting items. A separate
worker compares and publishes changed positive lot totals to Astrub using the
existing rate limiter and read-back verification. Set `[supabase] every` in the
sniffer config to adjust the wave interval (10 seconds by default).

The final wave is flushed when capture stops, including after a scanner failure
or cancellation. The terminal prints cumulative capture, database and Astrub
totals after both workers drain. Wave journals under `$XDG_DATA_HOME/hdv/scans`
are retained for recovery; failed waves are not automatically republished.

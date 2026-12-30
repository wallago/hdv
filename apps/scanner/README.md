# scanner

`hdv-scan` discovers categories in the live Dofus HDV sidebar. It captures the
selected Wayland output in memory, selects unchecked category boxes, and scrolls
inside the sidebar.

## Requirements

- Niri with the Wayland virtual pointer protocol enabled.
- `grim` for output capture.
- `wlrctl` for native Wayland windows or `xdotool` for fullscreen rootful Xwayland.
- Tesseract with French language data (`fra`). Pass `--language` for another
  game language.

## Usage

For a standalone scan, open the HDV results and run `hdv-scan --scan-item`.
For a session, run `hdv-session` **before logging into Dofus**. Capture starts
immediately. Log in, open the HDV and prepare your filters. When the panel
shows **Press Enter when ready**, press Enter in the terminal and switch
to Dofus within five seconds. Earlier Enter presses are ignored. Ctrl+C
cancels the wait.

By default the prompt requires a live average table. If already logged in,
`hdv-session --use-cache` also accepts a recent table at startup. Without
one it waits for login prices. The cache uses the configured world and port.

To import an existing `averages-v1.json` **known to be from Draconiros**,
run `env HDV_IMPORT_WORLD_ID=3 hdv-session --direct --use-cache` once.
This preserves the original timestamp and file. If unsure, start before
login to get a new table instead.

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

### Chart prediction

During a session the sniffer sends item and history responses through a
private Unix socket. It prefers the live table on the same connection.
Without one, it uses the last login table in
`$XDG_CACHE_HOME/hdv/averages-v2-3-5555.json` (normally under `~/.cache`)
for up to 24 hours across gateway IP changes. Files are separated by the
sniffer's `[capture] cache_world_id` (default 3 for Draconiros) and port.
The sniffer cannot verify the active world from packets. Capture one world
at a time and keep the configuration consistent with the logged-in world.
This setting only scopes chart hints. Astrub still targets Draconiros.
Cached values guide clicks only and are never
uploaded or exported. Offline replay leaves the cache untouched.
The scanner ignores responses captured before the click and rejects
conflicting item IDs. With a sniffer connection the scanner waits up to
250 ms for an item reply. The first matching reply shortens the remaining
wait to at most 20 ms. Standalone and history waits still use `refresh_ms`.

The first successful visual chart opening calibrates the current scan.
The scanner measures the rendered French price label from that same frame
and estimates how far the button moves with each digit and grouping space.
For example, `300 000 000` has nine digits and two spaces. If the label
width is uncertain, only previously measured formats are reused. The
first visual check retries a conflicting price width before clicking.
Successful predictions skip the item screenshot and price OCR. A prediction
cannot confirm icon presence. A miss clears calibration and triggers a
visual check. Start a new scan after changing display or UI scale.

Standalone scans, missing averages and unknown formats use the gold Kama
symbol and graph strokes in the item capture. Uncertain detections fall
back to price OCR. The chart header and close control still receive visual
checks, even when a matching history response arrives. Page OCR preserves
item names and resume keys.

### Row log

Each scan writes `$XDG_DATA_HOME/hdv/scans/last-scan.log` (normally under
`~/.local/share`), replacing the previous one. It lists every row of every
page with what happened to it: `opened`, `no chart`, `not confirmed` or
`already seen`. It also tells whether the name was read, reused from the page
before, or unreadable. Unreadable rows are still clicked. **Rows** in the panel
shows the totals. A page gap means that two pages had no row in common, so
rows between them may be missing. Lower `scroll_steps` if that happens.

The scan ends when two scrolls in a row change nothing. If the scrollbar shows
that items remain below, the scanner tries twice more, then stops with an error
so that the scan is marked as partial and can be resumed.

### Session display

`hdv-session` redraws a fixed panel four times per second in an interactive
terminal. The page bar shows the current row on the visible page. The
Supabase bar shows accepted waves out of the waves saved so far. Neither
bar estimates the total number of items on the market.

The indented times under the total show where it went. **Before**, **Scan** and
**After** add up to the total. **After** is the wait for Supabase and Astrub to
catch up once the scan is over. **Supabase**, **Diff** (reading Astrub prices to
compare them) and **Update** (publishing the differences and reading them back)
count the work of each task. They start during the scan, so they overlap it.

The scanner displays **Connected** only after receiving the socket greeting
or a matching response. Matched item and history counts show actual replies
within the response windows. A connection can work with zero average prices.
In that case targeting stays visual. **Cache** shows the table size and age.
**Lookups** counts cached, live and missing prices in the sniffer.
**Averages** counts matches accepted by the scanner. Reopening the HDV alone may
not resend the login table.

Use `hdv-session --plain` for compact scrolling logs or `hdv-session --debug`
for page lists, prices, sales, click coordinates and individual uploads.
Both flags work with `--resume`. Redirected session output uses plain logs.
The last scan counters remain available on a focus error.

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

### Diagnosing missed chart clicks

Run this in the terminal before login. The filter keeps startup prompts and
chart diagnostics visible while dropping packet logs.

```sh
hdv-session --direct --debug 2>&1 | grep --line-buffered -E 'HDV chart|Listening for average|press Enter|Switch to Dofus|ERROR|WARN' | tee hdv-chart.log
```

Each selection shows the sniffer ID, average (zero means unavailable),
layout (digits, spaces) and the calibration source. Presses show the target
in screenshot pixels and time since the item response. Only Xwayland
checks the cursor position. Compare history matches with visual results.
A recovered click reports the successful retry minus the prediction.
Positive dx means the retry moved right, positive dy means down.
A zero correction means the same coordinates worked on retry. It does
not prove when the game finished rendering.

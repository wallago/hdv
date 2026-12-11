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

Run the packaged scanner from a Niri session:

    nix run .#hdv-scan -- --list-outputs

List the connected outputs:

    just scanner::scan --list-outputs

List the visible Niri window metadata:

    just scanner::scan --list-windows

From the Nix dev shell, open the HDV category panel on an unrotated output,
then run:

    just scanner::scan --output DP-2 --json

The scanner seeks the top, clicks visibly unchecked boxes in a batch, then
captures the page again to verify selection before scrolling. It retries
boxes still visibly unchecked once. If any checkbox state remains uncertain
or unchecked, the scanner stops on that page.

The JSON report lists the latest observed state of each category in discovery
order. The `selection_attempts` field lists clicks sent successfully. The
scanner processes and verifies the bottom page before stopping, even if the
last scroll skipped overlapping categories. In that case it reports
`no_page_overlap` because the scan may have missed categories in between.
`reached_bottom` requires a confirmed top and bottom, overlapping pages,
and verified selections.

Category entries include the recognised name, label and checkbox bounds in
screenshot pixels, checkbox state when readable, and mean OCR confidence.

Scan the item results after selecting the desired categories:

    just scanner::scan --output DP-2 --scan-items --json

The scanner rewinds the results, visits fully visible cards, and skips items
already visited. It detects the end by comparing the item column after two
scroll attempts. The scrollbar can be obscured by a tooltip.

The scanner visits charts when their buttons are present. It confirms the
chart title before closing it and checks that the HDV is visible before
continuing. JSON includes the item name, category, card bounds, chart button
coordinates, and whether the chart was visited.

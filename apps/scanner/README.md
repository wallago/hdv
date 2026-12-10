# scanner

The hdv-scan binary is the read-only UI/OCR companion to hdv.

- hdv observes game network traffic and records structured market data.
- hdv-scan observes the visible game window and turns screenshots into text and screen coordinates.

## Current scope

Captures a Wayland screenshot with grim or reads an existing image, then runs Tesseract in TSV mode. Output contains recognised lines and word bounding boxes.

It can query Niri to list connected outputs/windows, capture one output, or crop a visible window by its title/app ID. The Niri window crop uses the active workspace's exposed layout geometry; if Niri cannot provide a visible position (for example, an unusual floating layout), capture the output instead.

It does not click, scroll, send input to Dofus, or buy/sell anything.

## Requirements

- Niri running for output/window discovery and targeted captures.
- grim for live screenshot capture.
- Tesseract with the French and English language data (fra and eng).

## Usage

Inspect connected monitors and their logical coordinates:
    cargo run -p hdv-scan -- --list-outputs

Find Dofus' app ID/title:
    cargo run -p hdv-scan -- --list-windows

Capture only one monitor (use the exact name from --list-outputs):
    cargo run -p hdv-scan -- --capture --output DP-1 --json

Save a screenshot for debugging:
    just scanner::scan --capture --output DP-2 --save-image /tmp/hdv.png

Capture only the visible Dofus window (case-insensitive title/app_id match):
    cargo run -p hdv-scan -- --capture --window dofus --json

Locate the Hôtel de vente panel and category viewport in a PNG screenshot:
    just scanner::scan --capture --window Ganymede --detect-hdv --json
    just scanner::scan --image /tmp/hdv.png --detect-hdv --json

JSON reports `title_anchor`, `panel.bounds`, and `panel.category_region` in
screenshot pixels. Right and bottom edges are exclusive. When a scrollbar is
visible, `panel.scrollbar` includes the track and thumb bounds plus `at_top` and
`at_bottom`. Targeted live captures also include the title's `logical_center`
in Wayland desktop coordinates.

List the categories visible in the screenshot:
    just scanner::scan --capture --output DP-2 --list-categories --json
    just scanner::scan --image /tmp/hdv.png --list-categories --json

Category JSON includes the label, label bounds, checkbox bounds, checkbox state,
and mean OCR confidence. The bounds use screenshot pixels and `checked` is
`null` when the screenshot does not establish a state.

Keep the original whole-desktop capture and image workflows:
    cargo run -p hdv-scan -- --capture --json
    cargo run -p hdv-scan -- --image ./hdv-market.png --json

Window matching must resolve to exactly one window; use --list-windows if a match is ambiguous. A window on an inactive workspace cannot be captured without changing workspaces, so switch to it first.

The existing hdv sniffer remains the source of structured price/history packets. This scanner remains read-only.

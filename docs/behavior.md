# HDV on Draconiros

Linux collects market prices. The phone compares crafts and split lots using
your budget and professions. The app never places orders or publishes prices
to Astrub. Profit assumes every listing sells at the displayed price.

## One-time setup

1. Import the HDV NixOS module, enable `programs.hdv.session = true;` and rebuild.
2. Copy the [sniffer configuration](../apps/sniffer/config.example.toml) to
   `~/.config/hdv/config.toml`. Use the same Supabase project as the phone.
   Keep the secret key on Linux in a file your user can read.
3. Sign in on the phone with an owner account and save your **Player settings**.
   Use a dedicated Draconiros project because captured lots have no server ID.

## Run a scan

Open the results you want in Dofus, then run this on Linux.

```sh
hdv-session
```

Press **Enter** in Zellij. Leave Dofus focused until scanning finishes.
When the scanner finishes or reports an error, Niri returns to the Ghostty
window that started the scan. The scanner matches the HDV pane title after
the last pipe and remembers the window ID before focusing the game. Sync can
continue in the terminal. After the price checks finish, pull down to refresh
on your phone.

```mermaid
flowchart TD
    A["Press Enter in Zellij"] --> B["Start capture and focus Dofus"]
    B --> C["Scan the selected HDV results"]
    C --> D{"Scan completed with prices?"}
    D -->|No| E["Stop without syncing"]
    D -->|Yes| F["Save locally and upload to Supabase"]
    F --> G["Read Astrub prices and cache results"]
    G --> H["Refresh the phone to compare listings"]
```

## What happens during a scan

1. **Start capture.** The Rust launcher opens a Zellij tab or session. Enter
   starts the sniffer, which waits for capture to be ready before starting
   `hdv-scan --output auto --scan-item --top -v`.
2. **Focus the game.** Niri finds the Dofus window and its display, focuses it,
   waits for the switch and checks focus again. You can start from a terminal
   on the same laptop screen. The game must already be running.
3. **Read the selected results.** The scanner rewinds the current results list,
   visits items and opens price charts when available. It uses screenshots and
   OCR to navigate. The sniffer collects the lot totals. The session does
   not cycle through every category.
4. **Save and upload.** After a successful scan the sniffer waits another
   500 ms for responses, drains capture and keeps the last lot observation
   per item. It saves the batch locally before uploading it to Supabase.
5. **Compare with Astrub.** Linux checks items queued from the phone first,
   then the remaining scanned items. It waits one second between requests
   and stops after three failures. The phone reads the cached results from
   Supabase. A refresh during this step may show partial results.

If the focus check detects a different window or workspace, scanning stops.
A cancelled, failed or empty scan skips sync. Return to the Zellij pane and
press Enter to retry. Once upload starts, a failed Astrub read does not undo
the upload.

## Run the local scanner with Cargo

From the repository root in the Nix dev shell, start a fresh Zellij session
with the local scanner and the installed NixOS capture wrapper. Replace 5
with the current game window ID.

```fish
cargo build --locked -p hdv-scan --bins
env PATH="/run/wrappers/bin:$PWD/target/debug:$PATH" cargo run --locked -p hdv-scan --bin hdv-session -- --window-id 5
```

If the launcher reattaches to an older Zellij session, that session can still
use its original environment. Close the old HDV session before testing a
different build. Running the scanner alone from an ordinary shell skips
capture and sync and does not create the HDV pane.

## Dofus inside Xwayland

When using `dofus-niri`, Niri sees the entire nested desktop as one window.
The scanner recognizes the launcher using the Xwayland process ID and its
parent command. Keep Dofus in front inside that desktop. Niri cannot detect
a switch to another application within the same X server.

If process information is unavailable, run `hdv-scan --list-windows` and
identify the Xwayland window hosting the game. For window ID 5, use
`hdv-session --window-id 5`. The ID can change after restarting the game.

## Which prices count

HDV compares **the total for the same item and lot size** on server 3. Each
of ×1, ×10, ×100 and ×1000 has its own Astrub timestamp. Reading the API again
does not make an old listing fresh.

The phone gets positive prices from the latest local observation per item
within 24 hours. An unavailable lot stays absent even if an older scan had a
price. Astrub dates use Europe/Paris time.

| Status | Meaning | What to do |
| --- | --- | --- |
| Verified | Both totals match and both observations are under 6 hours old. | Check stock in game before buying. |
| Aging | Matching observations are 6 to 24 hours old on at least one side. | Refresh the older observation. |
| Stale | An observation is over 24 hours old. | Check both dates and refresh the outdated source. |
| Mismatch | The totals differ within the 24-hour window. | Compare the same pack size in game. |
| Unverified | Evidence is missing, a timestamp is unusable, or a manual entry supersedes the scan. | Obtain a fresh scan and check Astrub. |

By default every purchase and sale in a calculation must be verified.
**Include unverified scans under 6h** also allows recent positive local scans
when Astrub is missing, older or different. Those deals are marked unverified.
A manual entry as recent as the scan or newer blocks that lot in both modes
until a newer scan arrives. Astrub alone cannot supply a missing local price.

## How the phone compares options

In **Player settings**, enter your wallet, **Keep aside** amount, character level and profession
levels, then tap **Save profile**. The settings stay on that device across
sign-ins. Character level 85 is informational. Each craft uses its own profession
level, so leave a profession blank to skip its recipes.

With 500,000 K in your wallet, a 50,000 K reserve and **Kamas to invest** set
to 500k, each option can cost at most **450,000 K including fees**. With no
wallet entered, the selected cap applies. Each row is an alternative, so buying
several rows can exceed your budget.

- **Crafts** loads recipes from DofusDB and prices one finished item at ×1.
  The shopping list combines whole lots to cover each ingredient. You pay
  for leftovers and repeated lots are assumed available at the same price.
- **Split lots** compares one large lot with every available smaller size.
  Splitting ×100 into ten ×10 listings incurs ten separate fees.
- **Verify** ranks missing item IDs by how many recipes they affect. A missing
  ×1 price for the finished product also blocks a craft.

The fee is 2% of each listing total, rounded down separately. Net profit is
sale revenue minus purchases and fees. ROI is net profit divided by purchases.
Only positive results within budget appear, sorted by net profit then ROI.
The app does not estimate demand, time to sell or relisting costs.

### Example from a past scan

For Cuir d’Empaillé (13919), the ×10 total was 7,889 K and ×1 was 1,487 K.
If both were current and verified, selling ten singles would give the following
result.

| Calculation | Kamas |
| --- | ---: |
| Buy one ×10 | 7,889 |
| List ten singles at 1,487 K | 14,870 |
| Pay ten fees of 29 K | 290 |
| Cash needed for purchase and fees | 8,179 |
| Net profit if all ten sell | **6,691** |

In that snapshot the ×10 price was 37 days old. **The default view excludes
this split.** The apparent spread was based on listings from different dates.

## Check a price or troubleshoot a scan

In **Verify**, find the item by ID. **Check Astrub** queues a read for the
next completed scan. For an immediate check on Linux, run the following.

```sh
hdv-sniffer --verify 13919
```

This updates the Astrub cache. To record a price you saw in game, expand
**Manual Linux command**. For example, if the full ×10 lot really costs
7,889 K, the command is `hdv-sniffer --manual 13919 10 7889`. This writes
an unverified observation to Supabase. Rescan to replace it with newer evidence.

| Symptom | Next step |
| --- | --- |
| Niri finds multiple clients or misses the game | Run `hdv-scan --list-windows`, then use `hdv-session --window-id 42` with the actual game ID. |
| Wrong display | Run `hdv-scan --list-outputs` and restrict the session to a connector, for example `hdv-session eDP-1`. |
| No Zellij wanted | Run `hdv-sniffer --scan-output auto -v` to start immediately. |
| No offers appear | Check profession levels, available budget, ingredient prices and the finished ×1 listing in **Verify**. |
| Upload fails after capture | Check the saved batch and the Supabase configuration before retrying. |

The default scan folder is `~/.local/share/hdv/scans/`, or
`$XDG_DATA_HOME/hdv/scans/` when set. Each completed batch has a timestamped
JSON file. The adjacent `*.changes.json` contains positive local totals missing
from or different on Astrub after successful reads. It omits failed reads and
does not flag matching but old totals. An empty difference list does not
prove every price was verified.

## Implementation references

- [Launcher](../apps/scanner/src/bin/hdv-session.rs) and [Niri focus checks](../apps/scanner/src/scan/focus.rs)
- [Capture and sync](../apps/sniffer/src/session.rs)
- [Price status](../apps/web/src/checks.ts), [budget](../apps/web/src/profile.ts) and [profit calculations](../apps/web/src/market.ts)

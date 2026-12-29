# HDV on Draconiros

Linux collects market prices. The phone compares crafts and split lots using
your budget and professions. The app never places orders. Linux can publish
scanned prices to Astrub. Profit assumes every listing sells at the displayed price.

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

Press **Enter** in Zellij and switch to Dofus within five seconds of the prompt.
Leave Dofus focused until scanning finishes.
When the scanner finishes or reports an error, Niri returns to the Ghostty
window that started the scan. The launcher remembers the focused Ghostty
window and the scanner can also find a unique HDV pane by title. Sync can
continue in the terminal. After the price checks finish, pull down to refresh
on your phone.

```mermaid
flowchart TD
    A["Press Enter in Zellij"] --> B["Switch to Dofus within five seconds"]
    B --> C["Scan the selected HDV results"]
    C --> D{"Scanner exited with prices and no cancellation?"}
    D -->|No| E["Stop without syncing"]
    D -->|Yes| F["Save locally and upload to Supabase"]
    F --> G["Read Astrub prices and cache results"]
    G --> I{"Draconiros publishing enabled and reads successful?"}
    I -->|Yes| J["Submit changed lots, read back and cache"]
    I -->|No| H["Refresh the phone to compare listings"]
    J --> H
```

## What happens during a scan

1. **Start capture.** The Rust launcher opens a Zellij tab or session. Enter
   starts the sniffer, which waits for capture to be ready before starting
   `hdv-scan --output auto --scan-item --top -v`.
2. **Switch to the game.** After five seconds the scanner reads the focused
   Niri window and its output. It never switches to Dofus on your behalf.
3. **Read the selected results.** The scanner rewinds the current results list,
   visits items and opens price charts when available. It uses screenshots and
   OCR to navigate. The sniffer collects the lot totals. The session does
   not cycle through every category.
4. **Save and upload.** When the scanner exits, the sniffer waits another
   500 ms for responses, drains capture and keeps the last lot observation
   per item. It saves the batch locally before uploading it to Supabase.
5. **Compare with Astrub.** Linux checks items queued from the phone first,
   then the remaining scanned items. It waits 250 ms between requests
   and stops after three failures. When Astrub answers "too many requests", it
   waits, retries up to three times and slows down for the rest of the run. The
   phone reads the cached results from Supabase. A refresh during this step may
   show partial results.

6. **Publish on Draconiros when enabled.** After all reads succeed, the
   sniffer submits changed or missing positive totals from this live scan
   to Astrub, one request per lot. It checks each item's current prices again
   and caches them in Supabase. A match confirms what Astrub displays.
   It can reflect your own submission. Manual entries and saved files are excluded.

### Enable public price contributions

Only use this on Draconiros. The sniffer assumes server 3 and cannot detect
a server switch. Run once in Fish to generate a persistent anonymous installation ID.

```fish
set -Ux HDV_ASTRUB_DRACONIROS_ID (cat /proc/sys/kernel/random/uuid)
```

Use a new Zellij session or `hdv-session --direct` so the sniffer inherits the
variable. Run `set -eU HDV_ASTRUB_DRACONIROS_ID` and restart the session to
disable publishing. The NixOS launcher prefers the installed sniffer wrapper.
Update it when deploying changes to the sniffer.

The sniffer skips observations at least an hour old or dated in the future.
A rejected submission stops further writes. Check the log and rescan for
fresh prices. The changes file records differences before publication.

### Recover an interrupted session

If a chart still appears open, the scanner waits another 250 ms. Only a
confirmed chart title and close button permit one more click. A persistent
chart or lost focus stops further input.

When the scanner fails with prices in memory, the running sniffer saves
`<timestamp>.partial.json` before uploading to Supabase. It compares and
publishes the observed lots under the same rules as a complete scan. The
session still exits with an error so the interruption is visible. Ctrl+C
during capture and empty scans skip sync. This recovery requires the sniffer
to remain running until it has saved the file.

After a partial sync, close the chart, keep the same filters and run
`hdv-session --resume` (add `--direct` to skip Zellij). It rewinds and skips
confirmed charts by item name and category from `visits.jsonl` in the scan
folder. It retries the interrupted item. Resume does not replay saved prices.
Use a normal session to start fresh after a cancellation, a failed upload
or a filter change. Successful completion clears the visit log.

## Run the local scanner with Cargo

From the repository root in the Nix dev shell, run the scanner alone.

```fish
cargo run --release -p hdv-scan -- --scan-item
```

For the full session, build the local binaries and use the installed NixOS capture wrapper.

```fish
cargo build --locked -p hdv-scan --bins
cargo run --locked -p hdv-scan --bin hdv-session -- --direct
```

Omit `--direct` to use Zellij. The standalone scanner leaves focus alone.

## Dofus inside Xwayland

Keep Dofus in front inside the fullscreen nested desktop. Niri sees the
whole X server as one window. Use output scale 1.0 and match the capture
resolution. The scanner reads the X display from the window title, checks
cursor placement and holds button 1 for 80 ms by default using separate
xdotool commands. Adjust [click and scroll settings](../apps/scanner/README.md#timing-and-scrolling)
in `~/.config/hdv-scan/config.toml` between scans.

## Which prices count

HDV compares **the total for the same item and lot size** on server 3. Each
of ×1, ×10, ×100 and ×1000 has its own Astrub timestamp. Reading the API again
does not make an old listing fresh.

The phone gets positive prices from the latest local observation per item
within seven days. An unavailable lot stays absent even if an older scan had a
price. Astrub dates use Europe/Paris time.

| Status | Meaning | What to do |
| --- | --- | --- |
| Verified | Both totals match and both observations are under 6 hours old. | Check stock in game before buying. |
| Aging | Matching observations are 6 to 24 hours old on at least one side. | Refresh the older observation. |
| Stale | An observation is over 24 hours old. | Check both dates and refresh the outdated source. |
| Mismatch | The totals differ within the 24-hour window. | Compare the same pack size in game. |
| Unverified | Evidence is missing, a timestamp is unusable, or a manual entry supersedes the scan. | Obtain a fresh scan and check Astrub. |

The phone uses the newest usable scan or cached Astrub price per lot.
Astrub-only estimates are unverified. Estimates at least a day old need
verification before buying. Prices over seven days old and future dates are
excluded. A newer manual entry blocks that lot until superseded.
**Verified prices only** requires a matching scan and Astrub total under six
hours old for every ingredient and sale. The phone can only see Astrub items
already cached by Linux. Use Verify to request more items.

## How the phone compares options

In **Player settings**, enter your wallet, **Keep aside** amount, character level and profession
levels, then tap **Save profile**. The settings stay on that device across
sign-ins. Character level 85 is informational. Each craft uses its own profession
level, so leave a profession blank to skip its recipes.

With 500,000 K in your wallet and 100,000 K kept aside, each option can
cost at most **400,000 K including fees**. Set a wallet before comparing
options. Each row is an alternative, so buying several can exceed your budget.

- **Crafts** loads recipes from DofusDB and prices one finished item at ×1.
  The shopping list combines whole lots to cover each ingredient. You pay
  for leftovers and repeated lots are assumed available at the same price.
- **Split lots** compares one large lot with every available smaller size.
  Splitting ×100 into ten ×10 listings incurs ten separate fees.
- **Verify** lists first the items whose price alone completes the most recipes,
  then those that affect the most. A missing ×1 price for the finished product
  also blocks a craft.

Sales count at today's cheapest price or the item's average over the last week, whichever is
lower. Today's cheapest listing is often above what people pay. A price over 1.5 times that
average is left out, and so is an item with no sales on its chart. **Crafts** counts those
recipes apart from the ones that miss a price, since scanning again rarely unlocks them. It also
counts the recipes that make no profit or cost more than your budget.

The fee is 2% of each listing total, rounded down separately. Net profit is
sale revenue minus purchases and fees. ROI is net profit divided by purchases.
Only positive results within budget appear, best net profit per day first. Between equals,
verified options win.

**How fast it sells** comes from the price chart Linux reads in game: the units the whole HDV
sold per day over the 7 full days before that reading. The app counts on 1 in 5 of those sales
being yours, as other sellers compete for the same buyers.

| Demand | Whole HDV units per day |
| --- | --- |
| Very fast | More than 1,000 |
| Fast | 100 through 1,000 |
| Bof | 10 to under 100 |
| To avoid | 1 to under 10 |
| Forbidden | Under 1 |
| Unknown | No recent sales volume |

Overview compares crafts and split lots. It skips Forbidden items even when
their estimated profit is high. They remain visible in the individual lists.
The duration beside demand estimates the time to sell your entire quantity.
Use Max K to limit purchases plus fees, and Profile to change your wallet.

The chart counts units, not lot sizes, so it cannot tell how many buyers want lots of 1.
The app does not estimate relisting costs.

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

In **Verify**, find the item by ID or a previously cached name. **Check Astrub** queues a read for the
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
| Focused window or output is unexpected | Run `hdv-scan --list-windows`, then use `hdv-session --window-id 42` with the actual game ID. |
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

# Changelog

## 0.1.13 - 2026-12-30

### 🐛 Bug Fixes

- *(sniffer)* Repair the build and the format and lint checks  by @wallago in [#72](https://github.com/wallago/hdv/pull/72)


**Full Changelog**: https://github.com/wallago/hdv/compare/v0.1.12...v0.1.13

## 0.1.12 - 2026-12-29

### 🚀 Features

- *(sniffer)* Synchronize scan waves in parallel  by @wallago in [#65](https://github.com/wallago/hdv/pull/65)
- *(sniffer)* Make the pause between Astrub requests a setting  by @wallago in [#63](https://github.com/wallago/hdv/pull/63)
- *(web)* Add mobile market overview, demand tiers and Android test builds  by @wallago in [#69](https://github.com/wallago/hdv/pull/69)

### 🐛 Bug Fixes

- *(web)* Space the fold-out arrow from its label on every page  by @wallago in [#70](https://github.com/wallago/hdv/pull/70)


**Full Changelog**: https://github.com/wallago/hdv/compare/v0.1.11...v0.1.12

## 0.1.11 - 2026-12-29

### 🚀 Features

- *(web)* Filter crafts by profession  by @wallago in [#67](https://github.com/wallago/hdv/pull/67)

### 🐛 Bug Fixes

- *(web)* Tell apart missing prices from crafts nobody buys  by @wallago in [#66](https://github.com/wallago/hdv/pull/66)


**Full Changelog**: https://github.com/wallago/hdv/compare/v0.1.10...v0.1.11

## 0.1.10 - 2026-12-29

### 🚀 Features

- *(web)* Show sale speed, realistic prices and which prices to check  by @wallago in [#60](https://github.com/wallago/hdv/pull/60)

### 🐛 Bug Fixes

- *(web)* Refresh on a pull from anywhere and show when prices were checked  by @wallago in [#61](https://github.com/wallago/hdv/pull/61)
- *(scanner)* Start hdv-session when no Zellij session is running  by @wallago in [#57](https://github.com/wallago/hdv/pull/57)
- *(scanner)* Adapt HDV footer detection and recover interrupted scans  by @wallago in [#58](https://github.com/wallago/hdv/pull/58)
- *(sniffer)* Read consumable prices next to their effects  by @wallago in [#53](https://github.com/wallago/hdv/pull/53)
- *(web)* Cap sale prices at 1.5x the item's chart average  by @wallago in [#52](https://github.com/wallago/hdv/pull/52)

### ⚡ Performance

- *(sniffer)* Shorten the pause between Astrub requests  by @wallago in [#59](https://github.com/wallago/hdv/pull/59)
- *(scanner)* Shorten click waits and configure scroll timing and distance  by @wallago in [#54](https://github.com/wallago/hdv/pull/54)


**Full Changelog**: https://github.com/wallago/hdv/compare/v0.1.9...v0.1.10

## 0.1.9 - 2026-12-21

### 🚀 Features

- *(web)* Use wallet balance and surface seven-day market estimates  by @wallago in [#50](https://github.com/wallago/hdv/pull/50)


**Full Changelog**: https://github.com/wallago/hdv/compare/v0.1.8...v0.1.9

## 0.1.8 - 2026-12-20

### 🚀 Features

- Sync completed scans in Rust and rank crafts and lot splits by current prices  by @wallago in [#46](https://github.com/wallago/hdv/pull/46)
- *(web)* Pull to refresh with monitor's spinner, drop the refresh button  by @wallago in [#45](https://github.com/wallago/hdv/pull/45)

### 🐛 Bug Fixes

- *(scanner)* Focus nested Dofus and detect warm gray HDV panels  by @wallago in [#48](https://github.com/wallago/hdv/pull/48)
- *(nix)* Pin the deals app's new pnpm dependency hash  by @wallago in [#47](https://github.com/wallago/hdv/pull/47)


**Full Changelog**: https://github.com/wallago/hdv/compare/v0.1.7...v0.1.8

## 0.1.7 - 2026-12-15

### 🚀 Features

- *(web)* Refresh the moves by pulling the page down  by @wallago in [#40](https://github.com/wallago/hdv/pull/40)
- *(web)* Show each move as buy, sell and wait steps  by @wallago in [#38](https://github.com/wallago/hdv/pull/38)
- Hdv scanner cli  by @wallago in [#37](https://github.com/wallago/hdv/pull/37)


**Full Changelog**: https://github.com/wallago/hdv/compare/v0.1.5...v0.1.7

## 0.1.5 - 2026-12-14

### 🚀 Features

- Best move and All moves, ranked by observed sales  by @wallago in [#35](https://github.com/wallago/hdv/pull/35)
- Hdv nix packages  by @wallago in [#34](https://github.com/wallago/hdv/pull/34)


**Full Changelog**: https://github.com/wallago/hdv/compare/v0.1.4...v0.1.5

## 0.1.4 - 2026-12-11

### 🚀 Features

- *(web)* Plan what to buy with a budget, on swipeable pages  by @wallago in [#27](https://github.com/wallago/hdv/pull/27)


**Full Changelog**: https://github.com/wallago/hdv/compare/v0.1.3...v0.1.4

## 0.1.3 - 2026-12-11

### 🚀 Features

- *(web)* Give the app a speckled egg icon  by @wallago in [#25](https://github.com/wallago/hdv/pull/25)


**Full Changelog**: https://github.com/wallago/hdv/compare/v0.1.2...v0.1.3

## 0.1.2 - 2026-12-11

### 🚀 Features

- *(web)* Show each item's price trend beside its deals  by @wallago in [#23](https://github.com/wallago/hdv/pull/23)
- *(sniffer)* Store each item's daily average from its price history  by @wallago in [#19](https://github.com/wallago/hdv/pull/19)
- *(web)* Look item names up on DofusDB first  by @wallago in [#17](https://github.com/wallago/hdv/pull/17)
- *(sniffer)* [**breaking**] Name the binary hdv  by @wallago in [#13](https://github.com/wallago/hdv/pull/13)
- *(nix)* Expose sniffer and deals packages with NixOS and home modules  by @wallago in [#11](https://github.com/wallago/hdv/pull/11)

### 🐛 Bug Fixes

- *(sniffer)* Stop reading look-alike lists as HDV prices  by @wallago in [#18](https://github.com/wallago/hdv/pull/18)
- *(sniffer)* Find HDV prices whatever their field numbers  by @wallago in [#16](https://github.com/wallago/hdv/pull/16)
- *(sniffer)* Log only prices and uploads at -v  by @wallago in [#15](https://github.com/wallago/hdv/pull/15)
- *(sniffer)* Read HDV prices from renamed messages by their shape  by @wallago in [#14](https://github.com/wallago/hdv/pull/14)
- *(nix)* Pin the deals app's pnpm dependency hash  by @wallago in [#12](https://github.com/wallago/hdv/pull/12)

### 🎨 Styling

- *(web)* Match the todo and skimmer apps' look  by @wallago in [#22](https://github.com/wallago/hdv/pull/22)


## New Contributors
* @dependabot[bot] made their first contribution in [#1](https://github.com/wallago/hdv/pull/1)

**Full Changelog**: https://github.com/wallago/hdv/compare/v0.1.1...v0.1.2

## 0.1.1 - 2026-12-08

### 🚀 Features

- *(web)* Build a signed Android APK on each release  by @wallago in [#8](https://github.com/wallago/hdv/pull/8)

### 🐛 Bug Fixes

- Build the release binaries on Linux and macOS  by @wallago in [#7](https://github.com/wallago/hdv/pull/7)


**Full Changelog**: https://github.com/wallago/hdv/compare/v0.1.0...v0.1.1

## 0.1.0 - 2026-12-08

### 🚀 Features

- *(web)* Switch from PWA to Tauri  by @wallago in [#5](https://github.com/wallago/hdv/pull/5)
- Store HDV prices in Supabase and list the best deals  by @wallago in [#4](https://github.com/wallago/hdv/pull/4)
- *(sniffer)* Passively capture and decode Dofus game traffic  by @wallago in [#3](https://github.com/wallago/hdv/pull/3)

### ⚙️ Miscellaneous Tasks

- Initial commit by @wallago


## New Contributors
* @wallago made their first contribution in [#6](https://github.com/wallago/hdv/pull/6)

<!-- generated by git-cliff -->

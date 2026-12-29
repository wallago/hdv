import 'just/nix.just'
import 'just/udeps.just'
import 'just/deny.just'
import 'just/audit.just'
import 'just/editorconfig.just'
import 'just/typos.just'
import 'just/lychee.just'
import 'just/git.just'
import 'just/github.just'
import 'just/release.just'
mod web 'apps/web'
mod sniffer 'apps/sniffer'
mod scanner 'apps/scanner'

# List all commands
default:
    @just --list

# Run every check before pushing
[group('ci')]
ci:
    @just nix-lint
    @just udeps
    @just deny
    @just audit
    @just editorconfig
    @just typos
    @just links
    @just workflows
    @just web::ci
    @just sniffer::ci
    @just scanner::ci

# Build a signed ARM64 test APK in dist/android using the Android flake shell.
[group('android')]
apk:
    nix develop .#android --command just web::apk "$PWD/dist/android"

# Publish a signed test build of the current pushed commit as a GitHub prerelease.
[group('android')]
apk-publish:
    #!/usr/bin/env bash
    set -euo pipefail
    repo="$(gh repo view --json nameWithOwner --jq .nameWithOwner)"
    sha="$(git rev-parse HEAD)"
    if [[ -n "$(git status --porcelain)" ]]; then
        echo "Commit or stash local changes before publishing." >&2
        exit 1
    fi
    gh api "repos/$repo/commits/$sha" --silent || {
        echo "Push this commit to $repo before publishing." >&2
        exit 1
    }
    out="$(mktemp -d)"
    trap 'rm -rf "$out"' EXIT
    nix develop .#android --command just web::apk "$out"
    if [[ "$(git rev-parse HEAD)" != "$sha" || -n "$(git status --porcelain)" ]]; then
        echo "Checkout changed during the build. Retry from a clean checkout." >&2
        exit 1
    fi
    gh release create "android-test-${sha:0:12}" "$out"/*.apk "$out"/*.apk.sha256 \
        --repo "$repo" --target "$sha" --prerelease --latest=false \
        --title "HDV Android test · ${sha:0:12}" --notes "Signed ARM64 test build of $sha."

# Scan a QR code to preview the web UI on a phone over trusted Wi-Fi.
[group('dev')]
live HOST="":
    just web::live {{quote(HOST)}}

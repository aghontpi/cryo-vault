#!/usr/bin/env bash

set -euo pipefail

if [[ $# -ne 2 ]]; then
    echo "Usage: $0 <notes-file> <checksum-manifest>" >&2
    exit 2
fi

notes="$1"
manifest="$2"

if [[ ! -s "$notes" ]]; then
    echo "Missing or empty release notes: $notes" >&2
    exit 1
fi

if [[ ! -s "$manifest" ]]; then
    echo "Missing or empty checksum manifest: $manifest" >&2
    exit 1
fi

if ! awk 'NF != 2 { bad = 1 } END { exit (bad || NR == 0) }' "$manifest"; then
    echo "Invalid checksum manifest: $manifest" >&2
    exit 1
fi

download_section="$(
    awk '
        /^## Download$/ { found = 1; next }
        found && /^#{2,3} / { exit }
        found { print }
        END { if (!found) exit 3 }
    ' "$notes"
)" || {
    echo "Release notes are missing a ## Download section: $notes" >&2
    exit 1
}

asset_count=0
cli_count=0
mcp_count=0
viewer_count=0
failures=0

while IFS= read -r asset; do
    asset_count=$((asset_count + 1))

    case "$asset" in
        cryo-vault-mcp-*)
            mcp_count=$((mcp_count + 1))
            ;;
        cryo-vault-ui-*)
            viewer_count=$((viewer_count + 1))
            ;;
        cryo-vault-*)
            cli_count=$((cli_count + 1))
            ;;
        *)
            echo "Unexpected asset in checksum manifest: $asset" >&2
            failures=$((failures + 1))
            ;;
    esac

    if ! grep -Fq -- "$asset" <<< "$download_section"; then
        echo "Release notes Download section is missing asset: $asset" >&2
        failures=$((failures + 1))
    fi
done < <(awk '{ print $2 }' "$manifest")

if [[ $asset_count -ne 18 ]]; then
    echo "Expected 18 binaries in checksum manifest; found $asset_count." >&2
    failures=$((failures + 1))
fi

if [[ $cli_count -eq 0 || $mcp_count -eq 0 || $viewer_count -eq 0 ]]; then
    echo "Checksum manifest must include CLI, MCP server, and viewer binaries." >&2
    failures=$((failures + 1))
fi

if [[ $failures -ne 0 ]]; then
    exit 1
fi

echo "Release notes list all $asset_count binaries: $cli_count CLI, $mcp_count MCP server, and $viewer_count viewer."

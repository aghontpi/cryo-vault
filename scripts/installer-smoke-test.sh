#!/usr/bin/env bash

set -euo pipefail

repo_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." >/dev/null 2>&1 && pwd)"
installer="$repo_dir/install.sh"
manifest="$repo_dir/Cargo.toml"
tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT

manifest_version="$(sed -n 's/^version = "\([^"]*\)"$/\1/p' "$manifest" | head -n 1)"
installer_version="$(sed -n 's/^DEFAULT_VERSION="\(v[^\"]*\)"$/\1/p' "$installer" | head -n 1)"
expected_version="v${manifest_version}"

if [[ -z "$manifest_version" || -z "$installer_version" ]]; then
    echo "Unable to read the crate or installer default version." >&2
    exit 1
fi
if [[ "$installer_version" != "$expected_version" ]]; then
    echo "Installer default $installer_version does not match crate version $expected_version." >&2
    exit 1
fi

bash "$installer" --help >"$tmp_dir/file-entry.out" 2>&1
bash -s -- --help <"$installer" >"$tmp_dir/stdin-entry.out" 2>&1

for output in "$tmp_dir/file-entry.out" "$tmp_dir/stdin-entry.out"; do
    if grep -Fq 'BASH_SOURCE[0]' "$output"; then
        echo "Installer printed an unset BASH_SOURCE error." >&2
        cat "$output" >&2
        exit 1
    fi
    if ! grep -Fq 'Usage: install.sh [options]' "$output"; then
        echo "Installer help did not run successfully." >&2
        cat "$output" >&2
        exit 1
    fi
done

printf 'Installer smoke test passed for %s and file/stdin entrypoints.\n' "$expected_version"

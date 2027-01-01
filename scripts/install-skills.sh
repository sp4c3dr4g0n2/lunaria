#!/usr/bin/env bash
# Vendors the pinned Claude Code skills listed in skills.lock into .claude/skills.
# Usage: scripts/install-skills.sh [dir-with-existing-clones]
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"; cache="${1:-$(mktemp -d)}"
while read -r repo rev path; do
  [[ -z "$repo" || "$repo" == \#* ]] && continue
  dir="$cache/${repo/\//__}"
  [[ -d "$dir" ]] || { git init -q "$dir"; git -C "$dir" fetch -q --depth 1 "https://github.com/$repo" "$rev"; git -C "$dir" checkout -q FETCH_HEAD; }
  name="$(basename "$path")"; dest="$root/.claude/skills/$name"
  rm -rf "$dest"; mkdir -p "$dest"
  tar -C "$dir/$path" --exclude=tests --exclude='test_*.py' --exclude=__pycache__ -cf - . | tar -C "$dest" -xf -
  [[ -f "$dest/SKILL.md" ]] || { echo "missing SKILL.md: $name" >&2; exit 1; }
done < "$root/skills.lock"
echo "installed $(find "$root/.claude/skills" -name SKILL.md | wc -l) skills"

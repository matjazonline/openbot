#!/usr/bin/env bash
# Print a reproducible digest of the working tree relative to HEAD: staged,
# unstaged, and untracked (non-ignored) content. Run from the repository root.
# Extra arguments are paths to exclude, normally the phase's record directory,
# e.g. plans/<topic>/phases/p07/docs (TASK.md, REVIEW.md, HANDOFF.md, logs/,
# agent-review-notes.md, agent-review-findings.md).
# Exclude only workflow artifacts, not deliverables.
# Optional flags (before excludes):
#   --manifest <path>   Write per-file SHA-256 snapshot metadata (JSON) for delta diffing.
#   --diff-from <path>  Print files added/modified/deleted relative to a prior --manifest file.
# Portable to macOS (bash 3.2, BSD userland) as well as GNU systems.
set -euo pipefail

manifest_out=""
diff_from=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --manifest)
      [[ $# -ge 2 ]] || { printf 'Missing argument for --manifest\n' >&2; exit 2; }
      manifest_out=$2
      shift 2
      ;;
    --diff-from)
      [[ $# -ge 2 ]] || { printf 'Missing argument for --diff-from\n' >&2; exit 2; }
      diff_from=$2
      shift 2
      ;;
    --)
      shift
      break
      ;;
    -*)
      printf 'Unknown option: %s\n' "$1" >&2
      exit 2
      ;;
    *)
      break
      ;;
  esac
done

orig_cwd=$PWD
cd "$(git rev-parse --show-toplevel)"
top=$(pwd -P)

resolve_caller_path() {
  local path=$1
  if [[ "$path" == /* ]]; then
    printf '%s\n' "$path"
  else
    printf '%s/%s\n' "$orig_cwd" "$path"
  fi
}

[[ -z "$manifest_out" ]] || manifest_out=$(resolve_caller_path "$manifest_out")
[[ -z "$diff_from" ]] || diff_from=$(resolve_caller_path "$diff_from")

if command -v sha256sum >/dev/null 2>&1; then
  sha256() { sha256sum; }
else
  sha256() { shasum -a 256; }
fi

# Print the repository-relative form of an exclude path. Relative paths are
# taken from the repository root; symlinks in existing ancestors are resolved.
relative_exclude() {
  local path=$1 dir rest=""
  [[ "$path" == /* ]] || path="$top/$path"
  while [[ "$path" == */ && "$path" != / ]]; do path=${path%/}; done
  dir=$path
  until [[ -d "$dir" ]]; do
    rest="/${dir##*/}$rest"
    dir=${dir%/*}
    [[ -n "$dir" ]] || dir=/
  done
  if [[ "$rest/" == */./* || "$rest/" == */../* ]]; then
    printf 'Exclude must not use . or .. below a missing directory: %s\n' "$1" >&2
    return 1
  fi
  path="$(cd "$dir" && pwd -P)$rest"
  if [[ "$path" != "$top"/?* ]]; then
    printf 'Exclude must be inside the repository: %s\n' "$1" >&2
    return 1
  fi
  printf '%s\n' "${path#"$top"/}"
}

pathspec=(.)
normalized_excludes=()
for path in "$@"; do
  path=$(relative_exclude "$path")
  normalized_excludes+=("$path")
  pathspec+=(":(top,exclude,literal)$path")
done

base=$(git rev-parse HEAD)
digest=$(
  {
    echo "base $base"
    git diff --no-ext-diff --no-textconv --cached HEAD --binary -- "${pathspec[@]}"
    git diff --no-ext-diff --no-textconv --binary -- "${pathspec[@]}"
    git ls-files --others --exclude-standard -z -- "${pathspec[@]}" \
      | LC_ALL=C sort -z \
      | while IFS= read -r -d '' file; do
          printf '%s\0' "$file"
          if [[ -L "$file" ]]; then
            printf 'symlink\0%s\0' "$(readlink -- "$file")"
          elif [[ -f "$file" ]]; then
            if [[ -x "$file" ]]; then printf 'executable\0'; else printf 'file\0'; fi
            sha256 < "$file"
          else
            printf 'Unsupported untracked file: %s\n' "$file" >&2
            exit 1
          fi
        done
  } | sha256 | cut -d' ' -f1
)

files_list=$(
  {
    git diff --cached HEAD --name-only -- "${pathspec[@]}"
    git diff --name-only -- "${pathspec[@]}"
    git ls-files --others --exclude-standard -- "${pathspec[@]}"
  } | LC_ALL=C sort -u
)

echo "base:   $base"
echo "digest: $digest"
echo "files:"
if [[ -n "$files_list" ]]; then
  printf '%s\n' "$files_list" | sed 's/^/  /'
fi

if [[ -n "$manifest_out" || -n "$diff_from" ]]; then
  python3 - "$base" "$digest" "$manifest_out" "$diff_from" "${normalized_excludes[@]}" <<'PY'
import hashlib, json, os, pathlib, subprocess, sys

base, digest, manifest_out, diff_from = sys.argv[1:5]
excludes = sys.argv[5:]
pathspec = ["."] + [f":(top,exclude,literal){p}" for p in excludes]

def git_lines(*args):
    out = subprocess.check_output(["git", *args], text=True)
    return [line for line in out.splitlines() if line]

changed = sorted(set(
    git_lines("diff", "--cached", "HEAD", "--name-only", "--", *pathspec)
    + git_lines("diff", "--name-only", "--", *pathspec)
    + git_lines("ls-files", "--others", "--exclude-standard", "--", *pathspec)
))

entries = {}
for rel in changed:
    p = pathlib.Path(rel)
    if p.is_symlink():
        target = os.readlink(p)
        entries[rel] = {"state": "symlink", "sha256": hashlib.sha256(target.encode("utf-8", "surrogateescape")).hexdigest()}
    elif p.is_file():
        h = hashlib.sha256()
        with p.open("rb") as fh:
            for chunk in iter(lambda: fh.read(1024 * 1024), b""):
                h.update(chunk)
        mode = "executable" if os.access(p, os.X_OK) else "file"
        entries[rel] = {"state": mode, "sha256": h.hexdigest()}
    else:
        entries[rel] = {"state": "deleted", "sha256": None}

payload = {
    "version": 1,
    "base": base,
    "digest": digest,
    "excludes": excludes,
    "files": entries,
}

if manifest_out:
    out_path = pathlib.Path(manifest_out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n")

if diff_from:
    prev = json.loads(pathlib.Path(diff_from).read_text())
    prev_files = prev.get("files", {})
    print("changed_since_prev:")
    if prev.get("base") != base:
        print(f"  base_changed: {prev.get('base')} -> {base}")
    diffs = []
    for rel in sorted(set(prev_files) | set(entries)):
        if rel not in prev_files:
            diffs.append(("A", rel))
        elif rel not in entries:
            diffs.append(("R", rel))
        elif prev_files[rel] != entries[rel]:
            diffs.append(("M", rel))
    if not diffs:
        print("  (none)")
    else:
        for code, rel in diffs:
            print(f"  {code} {rel}")
PY
fi

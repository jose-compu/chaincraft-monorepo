#!/usr/bin/env bash
# Affected test selection for local pre-push and CI job steps.
# See CONTRIBUTING.md and README.md (Local checks).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

usage() {
  cat <<'EOF'
Usage:
  affected-tests.sh diff-files BASE REF     # print changed paths (one per line)
  affected-tests.sh force-full BASE REF   # exit 0 if shared roots changed
  affected-tests.sh run-python BASE REF   # run pytest for the diff
  affected-tests.sh run-rust BASE REF     # run Rust tests for the diff
  affected-tests.sh run-typescript BASE REF
  affected-tests.sh run-spec BASE REF     # parity + vector drift
  affected-tests.sh hook PUSH_SHA         # pre-push: diff origin/main...PUSH_SHA
EOF
}

changed_files() {
  local base="$1" ref="$2"
  if ! git rev-parse --verify "$base^{commit}" >/dev/null 2>&1; then
    echo "::affected-tests:: base ref $base is not available" >&2
    return 1
  fi
  if ! git rev-parse --verify "$ref^{commit}" >/dev/null 2>&1; then
    echo "::affected-tests:: ref $ref is not available" >&2
    return 1
  fi
  git diff --name-only "$base" "$ref"
}

tree_changed() {
  local prefix="$1"
  shift
  local f
  for f in "$@"; do
  case "$f" in
    "$prefix"*) return 0 ;;
  esac
  done
  return 1
}

force_full_paths() {
  local f
  for f in "$@"; do
  case "$f" in
    SPEC/*|conformance/*|.github/*|tools/*|rust/Cargo.lock|typescript/package-lock.json|python/pyproject.toml|typescript/package.json|rust-toolchain|rust-toolchain.*)
      return 0
      ;;
  esac
  done
  return 1
}

cmd_force_full() {
  local base="$1" ref="$2"
  local files
  mapfile -t files < <(changed_files "$base" "$ref")
  if force_full_paths "${files[@]}"; then
    exit 0
  fi
  exit 1
}

cmd_run_python() {
  local base="$1" ref="$2"
  local files
  mapfile -t files < <(changed_files "$base" "$ref")
  if ! tree_changed python/ "${files[@]}"; then
    echo "No python/ changes; skipping."
    return 0
  fi
  if ! command -v pytest >/dev/null 2>&1 && ! python3 -m pytest --version >/dev/null 2>&1; then
    echo "pytest is not installed. Skip with: CHAINCRAFT_SKIP_HOOKS=1 git push --no-verify" >&2
    return 1
  fi
  local run_full=0
  local only_tests=1
  local f rel
  for f in "${files[@]}"; do
  case "$f" in
    python/*)
      case "$f" in
        python/tests/test_*.py) ;;
        python/*) run_full=1; only_tests=0 ;;
      esac
      ;;
  esac
  done
  cd python
  if [ "$run_full" -eq 1 ] || force_full_paths "${files[@]}"; then
    python3 -m pytest tests/ -v
    return
  fi
  local tests=()
  for f in "${files[@]}"; do
  case "$f" in
    python/tests/test_*.py)
      rel="${f#python/}"
      tests+=("$rel")
      ;;
  esac
  done
  if [ "${#tests[@]}" -eq 0 ]; then
    python3 -m pytest tests/ -v
  else
    python3 -m pytest "${tests[@]}" -v
  fi
}

cmd_run_rust() {
  local base="$1" ref="$2"
  local files
  mapfile -t files < <(changed_files "$base" "$ref")
  if ! tree_changed rust/ "${files[@]}" && ! force_full_paths "${files[@]}"; then
    echo "No rust/ changes; skipping."
    return 0
  fi
  if ! command -v cargo >/dev/null 2>&1; then
    echo "cargo is not installed. Skip with: CHAINCRAFT_SKIP_HOOKS=1 git push --no-verify" >&2
    return 1
  fi
  cd rust
  if command -v cargo-nextest >/dev/null 2>&1; then
    cargo nextest run --all-features
  else
    cargo test --all-features
  fi
}

cmd_run_typescript() {
  local base="$1" ref="$2"
  local files
  mapfile -t files < <(changed_files "$base" "$ref")
  if ! tree_changed typescript/ "${files[@]}" && ! force_full_paths "${files[@]}"; then
    echo "No typescript/ changes; skipping."
    return 0
  fi
  if ! command -v npm >/dev/null 2>&1; then
    echo "npm is not installed. Skip with: CHAINCRAFT_SKIP_HOOKS=1 git push --no-verify" >&2
    return 1
  fi
  cd typescript
  local full=0
  local f
  for f in "${files[@]}"; do
  case "$f" in
    typescript/src/*|typescript/tsconfig*|typescript/package.json|typescript/package-lock.json)
      full=1
      ;;
  esac
  done
  if [ "$full" -eq 1 ] || force_full_paths "${files[@]}"; then
    npm test
    return
  fi
  local tests=()
  for f in "${files[@]}"; do
  case "$f" in
    typescript/test/*.test.ts) tests+=("${f#typescript/}") ;;
  esac
  done
  if [ "${#tests[@]}" -eq 0 ]; then
    npm test
  else
    node --test "${tests[@]}"
  fi
}

cmd_run_spec() {
  local base="$1" ref="$2"
  local files
  mapfile -t files < <(changed_files "$base" "$ref")
  local spec=0 vec=0
  local f
  for f in "${files[@]}"; do
  case "$f" in
    SPEC/*) spec=1 ;;
    conformance/*) vec=1 ;;
  esac
  done
  if [ "$spec" -eq 0 ] && [ "$vec" -eq 0 ] && ! force_full_paths "${files[@]}"; then
    echo "No SPEC/ or conformance/ changes; skipping."
    return 0
  fi
  python3 tools/parity_check.py
  python3 conformance/generate_vectors.py
  if ! git diff --quiet -- conformance/vectors/; then
    echo "conformance/vectors/ drifted after generate_vectors.py" >&2
    git diff -- conformance/vectors/
    return 1
  fi
}

cmd_hook() {
  local push_sha="$1"
  if ! git rev-parse --verify origin/main >/dev/null 2>&1; then
    echo "origin/main is not available. Fetch remotes or skip: CHAINCRAFT_SKIP_HOOKS=1 git push --no-verify" >&2
    return 1
  fi
  local base="origin/main"
  local files
  mapfile -t files < <(changed_files "$base" "$push_sha")
  local py=0 rs=0 ts=0 sp=0
  local f
  for f in "${files[@]}"; do
  case "$f" in
    python/*) py=1 ;;
    rust/*) rs=1 ;;
    typescript/*) ts=1 ;;
    SPEC/*|conformance/*) sp=1 ;;
  esac
  done
  local ff=0
  if force_full_paths "${files[@]}"; then ff=1; fi
  if [ "$ff" -eq 1 ]; then
    py=1
    rs=1
    ts=1
    sp=1
  fi
  if [ "$py" -eq 1 ]; then cmd_run_python "$base" "$push_sha"; fi
  if [ "$rs" -eq 1 ]; then cmd_run_rust "$base" "$push_sha"; fi
  if [ "$ts" -eq 1 ]; then cmd_run_typescript "$base" "$push_sha"; fi
  if [ "$sp" -eq 1 ]; then cmd_run_spec "$base" "$push_sha"; fi
  echo "pre-push checks passed."
}

main() {
  local cmd="${1:-}"
  shift || true
  case "$cmd" in
    diff-files) changed_files "$1" "$2" ;;
    force-full) cmd_force_full "$1" "$2" ;;
    run-python) cmd_run_python "$1" "$2" ;;
    run-rust) cmd_run_rust "$1" "$2" ;;
    run-typescript) cmd_run_typescript "$1" "$2" ;;
    run-spec) cmd_run_spec "$1" "$2" ;;
    hook) cmd_hook "$1" ;;
    -h|--help|"") usage; exit "${cmd:+0}"; exit 1 ;;
    *) echo "unknown command: $cmd" >&2; usage; exit 1 ;;
  esac
}

main "$@"
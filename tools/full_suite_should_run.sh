#!/usr/bin/env bash
# Decide whether the scheduled full-suite workflow should run tests.
set -euo pipefail

OUTPUT_FILE="${1:-/dev/stdout}"
EVENT_NAME="${GITHUB_EVENT_NAME:-}"
REPO="${GITHUB_REPOSITORY:-}"

emit() {
  echo "run_suite=$1" >>"$OUTPUT_FILE"
}

if [ "$EVENT_NAME" = "workflow_dispatch" ]; then
  emit true
  exit 0
fi

if [ "$EVENT_NAME" != "schedule" ]; then
  emit false
  exit 0
fi

MAIN_SHA="$(gh api "repos/${REPO}/commits/main" --jq .sha)"
LAST_RUN_ID=""
LAST_HEAD=""
LAST_COMPLETED=""

while IFS= read -r row; do
  run_id="$(echo "$row" | jq -r .id)"
  head="$(echo "$row" | jq -r .head_sha)"
  completed="$(echo "$row" | jq -r .updated_at)"
  py_job="$(gh api "repos/${REPO}/actions/runs/${run_id}/jobs" --jq '.jobs[] | select(.name == "python (3.9)") | .conclusion' | head -1)"
  parity_job="$(gh api "repos/${REPO}/actions/runs/${run_id}/jobs" --jq '.jobs[] | select(.name == "parity gate") | .conclusion' | head -1)"
  if [ "$parity_job" = "success" ] && [ "$py_job" = "success" ]; then
    LAST_RUN_ID="$run_id"
    LAST_HEAD="$head"
    LAST_COMPLETED="$completed"
    break
  fi
done < <(gh api "repos/${REPO}/actions/workflows/full-suite.yml/runs?per_page=30" --jq '.workflow_runs[] | {id, head_sha, updated_at}')

if [ -z "$LAST_RUN_ID" ]; then
  emit true
  exit 0
fi

if [ "$MAIN_SHA" != "$LAST_HEAD" ]; then
  emit true
  exit 0
fi

LAST_EPOCH="$(date -d "$LAST_COMPLETED" +%s)"
while IFS= read -r tag; do
  [ -z "$tag" ] && continue
  tag_json="$(gh api "repos/${REPO}/git/ref/tags/${tag}" 2>/dev/null || true)"
  [ -z "$tag_json" ] && continue
  if echo "$tag_json" | jq -e .object.type >/dev/null 2>&1; then
    obj_type="$(echo "$tag_json" | jq -r .object.type)"
    if [ "$obj_type" = "tag" ]; then
      tag_sha="$(echo "$tag_json" | jq -r .object.sha)"
      tag_date="$(gh api "repos/${REPO}/git/tags/${tag_sha}" --jq .tagger.date 2>/dev/null || echo "")"
    else
      commit_sha="$(echo "$tag_json" | jq -r .object.sha)"
      tag_date="$(gh api "repos/${REPO}/git/commits/${commit_sha}" --jq .committer.date)"
    fi
  else
    continue
  fi
  [ -z "$tag_date" ] && continue
  tag_epoch="$(date -d "$tag_date" +%s)"
  if [ "$tag_epoch" -gt "$LAST_EPOCH" ]; then
    emit true
    exit 0
  fi
done < <(gh api "repos/${REPO}/git/refs/tags" --jq '.[].ref' | sed 's#refs/tags/##' | grep -E '^v[0-9]')

emit false
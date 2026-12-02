#!/usr/bin/env bash
# @spec DEPLOY-CI-008
# GitHub settings that keep every change to main going through a pull request: the
# repository's own protection, plus a check that the organization's ruleset is in force.
#
#   scripts/github-protection.sh [check|apply]     (default: check)
#
# check  compares the live settings with the ones below and exits 1 on any difference.
# apply  writes them, then checks. Needs `gh` logged in with admin rights on the repo,
#        so it runs by hand, not in CI.
set -euo pipefail

REPO="chainringlabs/turfops"

# The repository's own protection on main. A PUT replaces it, so every field is stated:
# - a PR is required, with no approvals (the owner is the only reviewer);
# - the Backend, Frontend, Supply-chain, image-build and workflow-lint jobs are required,
#   up-to-date checks, because Renovate auto-merges dependency updates and nothing else would stop
#   a red one;
# - the owner keeps an emergency path (enforce_admins off): deployment design, Decisions;
# - force-pushes and deleting main stay off.
PROTECTION='{
  "required_status_checks": {
    "strict": true,
    "checks": [
      { "context": "Backend (Rust)", "app_id": 15368 },
      { "context": "Frontend (React/TypeScript)", "app_id": 15368 },
      { "context": "Supply chain / Scan", "app_id": 15368 },
      { "context": "image / Build", "app_id": 15368 },
      { "context": "Lint / Workflows", "app_id": 15368 }
    ]
  },
  "enforce_admins": false,
  "required_pull_request_reviews": {
    "required_approving_review_count": 0,
    "dismiss_stale_reviews": false,
    "require_code_owner_reviews": false,
    "require_last_push_approval": false
  },
  "restrictions": null,
  "required_linear_history": false,
  "allow_force_pushes": false,
  "allow_deletions": false,
  "block_creations": false,
  "required_conversation_resolution": false,
  "lock_branch": false,
  "allow_fork_syncing": false
}'

# Repository settings: merged PR branches are deleted.
REPO_SETTINGS='{ "delete_branch_on_merge": true }'

# What the organization's ruleset must contribute on main. It is set once for every
# repository in the organization, so this script only checks it:
# - a PR is required, and force-pushes and deleting main are forbidden;
# - GitGuardian is a required check (a leaked secret cannot be undone).
ORG_BASELINE='{
  "org_baseline": {
    "pull_request": true,
    "gitguardian_required": true,
    "non_fast_forward": true,
    "deletion": true
  }
}'

# The live settings in the same shape as the desired ones, keys sorted.
live() {
  local protection repo org
  protection=$(gh api "repos/$REPO/branches/main/protection" --jq '{
    required_status_checks: {
      strict: .required_status_checks.strict,
      checks: ([.required_status_checks.checks[] | {context, app_id}] | sort_by(.context))
    },
    enforce_admins: .enforce_admins.enabled,
    required_pull_request_reviews: (.required_pull_request_reviews | {
      required_approving_review_count, dismiss_stale_reviews,
      require_code_owner_reviews, require_last_push_approval
    }),
    restrictions: (.restrictions // null),
    required_linear_history: .required_linear_history.enabled,
    allow_force_pushes: .allow_force_pushes.enabled,
    allow_deletions: .allow_deletions.enabled,
    block_creations: .block_creations.enabled,
    required_conversation_resolution: .required_conversation_resolution.enabled,
    lock_branch: .lock_branch.enabled,
    allow_fork_syncing: .allow_fork_syncing.enabled
  }')
  repo=$(gh api "repos/$REPO" --jq '{delete_branch_on_merge}')
  org=$(gh api "repos/$REPO/rules/branches/main" --jq '
    [.[] | select(.ruleset_source_type == "Organization")] as $rules
    | {org_baseline: {
        pull_request: any($rules[]; .type == "pull_request"),
        gitguardian_required: any($rules[]; .type == "required_status_checks" and
          any(.parameters.required_status_checks[]; .context == "GitGuardian Security Checks")),
        non_fast_forward: any($rules[]; .type == "non_fast_forward"),
        deletion: any($rules[]; .type == "deletion")
      }}')
  jq -S -n --argjson p "$protection" --argjson r "$repo" --argjson o "$org" '$p + $r + $o'
}

desired() {
  jq -S -n --argjson p "$PROTECTION" --argjson r "$REPO_SETTINGS" --argjson o "$ORG_BASELINE" \
    '($p | .required_status_checks.checks |= sort_by(.context)) + $r + $o'
}

check() {
  if diff <(desired) <(live) >/dev/null; then
    echo "main protection, repo settings and the organization baseline match."
  else
    echo "Differences (< wanted, > live):"
    diff <(desired) <(live) || true
    return 1
  fi
}

case "${1:-check}" in
  check)
    check
    ;;
  apply)
    gh api -X PUT "repos/$REPO/branches/main/protection" --input - <<<"$PROTECTION" >/dev/null
    gh api -X PATCH "repos/$REPO" --input - <<<"$REPO_SETTINGS" >/dev/null
    check
    ;;
  *)
    echo "usage: $0 [check|apply]" >&2
    exit 2
    ;;
esac

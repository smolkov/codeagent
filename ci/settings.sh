#!/bin/sh
# Checks the GitHub settings that guard a release (RFC 0049), read-only:
# one line per setting, `ok` or what differs; exit 1 if anything differs.
# It changes nothing; readme.md, "Release", says how to set them.
#
#   ci/settings.sh [OWNER/REPO]
#
# Needs `gh`, logged in with a token that can read the repository's
# settings (the pipelines' token cannot). The repository defaults to the
# GitHub remote `origin`. $CODEAGENT_GH replaces `gh` (tests).

. "$(dirname -- "$0")/common.sh"

gh=${CODEAGENT_GH:-gh}
repo=${1:-$(git remote get-url origin 2>/dev/null |
    sed -n 's#^\(git@github\.com:\|https://github\.com/\)\([^/]*/[^/]*\)$#\2#p' | sed 's/\.git$//')}
[ -n "$repo" ] || fail "no GitHub repository: give OWNER/REPO"
command -v "$gh" >/dev/null 2>&1 || fail "$gh not found; install the GitHub CLI and log in"

failed=0
pass() { printf 'ok   %s\n' "$1"; }
differs() { printf 'FAIL %s\n' "$1"; failed=1; }

# api PATH JQ: the answer, or nothing when the call fails (404: not set);
# gh prints the error's body too, so a failed call's output is dropped.
api() {
    if out=$("$gh" api "repos/$repo${1:+/$1}" --jq "$2" 2>/dev/null); then
        printf '%s\n' "$out"
    fi
}

has() {
    case ",$1," in *",$2,"*) return 0 ;; *) return 1 ;; esac
}

# Tags v*: a ruleset that restricts creating, updating and deleting them.
tags=no
for id in $(api rulesets '.[] | select(.target == "tag" and .enforcement == "active") | .id'); do
    set -- $(api "rulesets/$id" '[(.conditions.ref_name.include | join(",")), ([.rules[].type] | join(","))] | join(" ")')
    include=${1:-} types=${2:-}
    if { has "$include" "refs/tags/v*" || has "$include" "~ALL"; } &&
        has "$types" creation && has "$types" update && has "$types" deletion; then
        tags=yes
    fi
done
if [ "$tags" = yes ]; then pass "tags v*: only you create, move or delete them"; else
    differs "tags v*: no active tag ruleset restricts creation, update and deletion of refs/tags/v*"
fi

# main: no force push, no deletion. Checks are not required, so the
# maintainer can push directly (RFC 0049, "Decisions").
types=$(api rules/branches/main '[.[].type] | join(",")')
missing=""
for rule in non_fast_forward deletion; do
    has "$types" "$rule" || missing="$missing $rule"
done
if [ -z "$missing" ]; then pass "main: no force push, no deletion"; else
    differs "main: rules missing:$missing"
fi

# environment NAME POLICY: a required reviewer, no admin bypass, and only
# the deployment ref POLICY (`tag:v*`, `branch:main`).
environment() {
    # The rules come last: they may be empty, and word splitting drops an
    # empty field.
    set -- "$1" "$2" $(api "environments/$1" '[(.can_admins_bypass | tostring), ((.deployment_branch_policy.custom_branch_policies // false) | tostring), ([.protection_rules[].type] | join(","))] | join(" ")')
    name=$1 policy=$2 bypass=${3:-} custom=${4:-} rules=${5:-}
    if [ -z "$bypass" ]; then
        differs "environment $name: does not exist"
        return
    fi
    problems=""
    has "$rules" required_reviewers || problems="$problems; no required reviewer"
    [ "$bypass" = false ] || problems="$problems; admins can bypass it"
    if [ "$custom" = true ]; then
        policies=$(api "environments/$name/deployment-branch-policies" '[.branch_policies[] | .type + ":" + .name] | join(",")')
        [ "$policies" = "$policy" ] || problems="$problems; deploys from ${policies:-nothing}, not only $policy"
    else
        problems="$problems; deploys from any ref, not only $policy"
    fi
    if [ -z "$problems" ]; then pass "environment $name: reviewer, no bypass, only $policy"; else
        differs "environment $name: ${problems#; }"
    fi
}
environment crates-io "tag:v*"
environment live "branch:main"

# Actions: pinned by commit.
if [ "$(api actions/permissions .sha_pinning_required)" = true ]; then
    pass "actions: pinning by commit required"
else
    differs "actions: pinning by commit is not required"
fi

# Dependabot security updates (they need the alerts).
status=$(api "" .security_and_analysis.dependabot_security_updates.status)
if [ "$status" = enabled ]; then pass "dependabot: security updates on"; else
    differs "dependabot: security updates ${status:-unknown}"
fi

[ "$failed" = 0 ] || fail "settings of $repo differ from readme.md, \"Release\" (RFC 0049)"
say "settings of $repo ok"

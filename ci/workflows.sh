#!/bin/sh
# Checks of the pipeline files (RFC 0049), so that a careless edit does not
# undo their hardening. Fails, naming file and line, when:
#
# - a `uses:` is not pinned by a 40-character commit (local ./ excepted);
# - an actions/checkout step keeps the token (no persist-credentials: false);
# - `secrets.` is in a workflow's or a job's `env:` (only steps may carry
#   secrets);
# - a workflow runs on `pull_request_target` or `workflow_run`;
# - `cargo publish` compiles (no --no-verify);
# - a GitLab job with `artifacts:` restores a cache (no `cache: []`).
#
#   ci/workflows.sh [WORKFLOW_DIR [GITLAB_FILE]]
#
# Line-based: the files are written in one style; this is a guard, not a
# YAML parser.

. "$(dirname -- "$0")/common.sh"

workflows=${1:-.github/workflows}
gitlab=${2:-.gitlab-ci.yml}

problems=""
for file in "$workflows"/*.yml; do
    [ -f "$file" ] || continue
    found=$(awk -v file="$file" '
        function report(line, text) { printf "%s:%d: %s\n", file, line, text }
        function end_step() {
            if (checkout && !persist) report(checkout, "actions/checkout keeps the token: add persist-credentials: false")
            checkout = 0; persist = 0
        }
        { line = $0; sub(/[ \t]+#.*$/, "", line) }
        line ~ /^[ \t]*#/ { next }
        # A new step, or a line less indented than a step: the step ends.
        match(line, /^ *- /) { end_step() }
        match(line, /^ {0,4}[a-z_-]+:/) { end_step() }
        line ~ /(pull_request_target|workflow_run)/ {
            report(NR, "runs on pull_request_target or workflow_run")
        }
        match(line, /uses: *[^ ]+/) {
            ref = substr(line, RSTART, RLENGTH); sub(/uses: */, "", ref)
            sha = ref; sub(/^[^@]*@/, "", sha)
            pinned = (ref ~ /@[0-9a-f]+$/ && length(sha) == 40)
            if (ref !~ /^\.\// && !pinned) report(NR, "not pinned by commit: " ref)
            if (ref ~ /^actions\/checkout@/) checkout = NR
        }
        line ~ /persist-credentials: *false/ { persist = 1 }
        # env: of the workflow (indent 0) or of a job (indent 4).
        match(line, /^ *env:/) {
            indent = index(line, "e") - 1
            job_env = (indent == 0 || indent == 4); env_indent = indent; next
        }
        job_env {
            if (line ~ /^ *$/) next
            i = match(line, /[^ ]/) - 1
            if (i <= env_indent) job_env = 0
            else if (line ~ /secrets\./) report(NR, "a secret in the env: of a job or workflow; put it on the step")
        }
        line ~ /cargo publish/ && line !~ /--no-verify/ {
            report(NR, "cargo publish compiles while it holds the token: add --no-verify")
        }
        END { end_step() }
    ' "$file")
    [ -z "$found" ] || problems="$problems$found
"
done

if [ -f "$gitlab" ]; then
    found=$(awk -v file="$gitlab" '
        function report(line, text) { printf "%s:%d: %s\n", file, line, text }
        function end_job() {
            if (job != "" && artifacts && !nocache) report(start, "job " job " has artifacts: and restores a cache: add cache: []")
            job = ""; artifacts = 0; nocache = 0
        }
        { line = $0; sub(/[ \t]+#.*$/, "", line) }
        line ~ /^[ \t]*#/ { next }
        # A key at column 0 ends a job; job names may hold colons.
        line ~ /^[^ \t#]/ {
            end_job()
            # `build:aarch64:` is a job; `stages: [...]` is a key with a value.
            name = line
            if (name ~ /:[ \t]*$/) sub(/:[ \t]*$/, "", name)
            else sub(/:.*$/, "", name)
            if (name !~ /^\./ && name !~ /^(variables|workflow|stages|default|include)$/) { job = name; start = NR }
        }
        job != "" && line ~ /^  artifacts:/ { artifacts = 1 }
        job != "" && line ~ /^  cache: *\[\] *$/ { nocache = 1 }
        line ~ /cargo publish/ && line !~ /--no-verify/ {
            report(NR, "cargo publish compiles while it holds the token: add --no-verify")
        }
        END { end_job() }
    ' "$gitlab")
    [ -z "$found" ] || problems="$problems$found
"
fi

if [ -n "$problems" ]; then
    printf '%s' "$problems" | while IFS= read -r line; do
        [ -n "$line" ] && printf 'ci: error: %s\n' "$line" >&2
    done
    fail "the pipeline files lost their hardening (RFC 0049)"
fi
say "pipeline files ok"

#!/usr/bin/env bash
# Check the commit range introduced by a change, or all of HEAD without a base.
set -euo pipefail

base=${1:-}
tip=$(git rev-parse --verify --end-of-options "${2:-HEAD}^{commit}")
range=$tip
if [[ -n "$base" && ! "$base" =~ ^0+$ ]]; then
    base=$(git rev-parse --verify --end-of-options "$base^{commit}")
    range="$base..$tip"
fi

# Match known service addresses and names explicitly marked as bots. A human's
# display name or employer alone is insufficient to identify a bot.
github_bot='([0-9]+\+)?((github[-_])?copilot|command[-_]?code(bot)?)(\[bot\])?'
service_mail="<${github_bot}@users\.noreply\.github\.com>[[:space:]]*$"
service_mail+='|<(noreply|no-reply|command[-_]?codebot)@commandcode\.ai>[[:space:]]*$'
bot_name='^((github[ _-]?)?copilot|command[ _-]?code(bot)?)[[:space:]]*\[bot\]([[:space:]]|<|$)'

commits=$(git rev-list "$range")
failed=0
while IFS= read -r commit; do
    [[ -n "$commit" ]] || continue
    coauthors=$(git show -s --format='%(trailers:key=Co-authored-by,valueonly,unfold=true)' "$commit")
    if LC_ALL=C grep -Eiq "$service_mail|$bot_name" <<< "$coauthors"; then
        printf '%s contains an automatic Copilot or CommandCode co-author trailer.\n' "$commit" >&2
        failed=1
    fi
done <<< "$commits"

exit "$failed"

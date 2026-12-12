path=$1
branch=$2
expected=$3
dirty() { printf '@@dirty %s\n' "$1"; exit 0; }
cd "$path" || fail 'cannot enter the issue worktree'
git check-ref-format "refs/heads/$branch" || fail 'invalid issue branch'
[ "$(git symbolic-ref -q HEAD)" = "refs/heads/$branch" ] || dirty "check out $branch before review"
uncommitted .
[ "$count" = 0 ] || dirty "commit or put away the uncommitted files on $branch and push before review"
head=$(git rev-parse --verify HEAD) || fail 'cannot read HEAD'
[ -z "$expected" ] || [ "$head" = "$expected" ] || dirty "the submitted commit differs from the head of $branch"
run 'fetch the default and issue branches' git fetch --quiet --no-tags origin '+HEAD:refs/temet-work/review-default' "+refs/heads/$branch:refs/remotes/origin/$branch"
target=$(git ls-remote --symref origin HEAD) || fail 'cannot read the remote default branch'
default=$(printf '%s\n' "$target" | awk '$1=="ref:" && $3=="HEAD" {sub(/^refs\/heads\//,"",$2);print $2}')
[ -n "$default" ] || fail 'the remote has no named default branch'
[ "$branch" != "$default" ] || dirty "the issue must use a branch other than $default"
base=$(git rev-parse --verify refs/temet-work/review-default) || fail 'cannot read the default branch'
remote=$(git rev-parse --verify "refs/remotes/origin/$branch") || fail 'cannot read the remote issue branch'
[ "$remote" = "$head" ] || dirty "the remote and local heads of $branch differ. Reconcile and push the issue branch before review"
[ "$(printf '%s\n' "$target" | awk '$2=="HEAD" {print $1}')" = "$base" ] || fail 'the default branch moved during the fetch'
if git merge-base --is-ancestor "$base" "$head"; then
    printf '@@current %s %s\n' "$base" "$head"
    exit 0
fi
git merge-base "$base" "$head" >/dev/null || fail 'the two branches have no common base'
count=$(git rev-list --first-parent --count "$head..$base") || fail 'cannot count the merged commits'
merged=$(git log --first-parent -n 30 --format='%x09%H %s' --name-only "$head..$base" | awk '
    /^\t/ { if (line != "") print line; line = substr($0, 2, 241); files = 0; next }
    NF && ++files <= 20 { line = line (files == 1 ? " | " : ", ") substr($0, 1, 200) }
    END { if (line != "") print line }
') || fail 'cannot list the merged commits'
[ "$(git rev-parse HEAD)" = "$head" ] && [ "$(git symbolic-ref -q HEAD)" = "refs/heads/$branch" ] || dirty 'the checked out branch changed during the fetch'
[ ! -d "$(git rev-parse --git-path rebase-merge)" ] && [ ! -d "$(git rev-parse --git-path rebase-apply)" ] || dirty "finish the rebase already in progress on $branch"
if ! why=$(git -c rebase.updateRefs=false -c rebase.autoStash=false rebase --quiet "$base" 2>&1); then
    files=$(git diff --name-only --diff-filter=U | head -n 30 | cut -c1-200 | paste -sd ',' -)
    if [ -d "$(git rev-parse --git-path rebase-merge)" ] || [ -d "$(git rev-parse --git-path rebase-apply)" ]; then
        run 'abort the failed rebase' git rebase --abort
    fi
    [ -n "$files" ] || fail "cannot rebase $branch" "$why"
    printf '@@conflict %s %s %s\n' "$branch" "$default" "$files"
    exit 0
fi
new=$(git rev-parse --verify HEAD) || fail 'cannot read the rebased commit'
[ "$(git symbolic-ref -q HEAD)" = "refs/heads/$branch" ] || dirty 'the branch changed during the rebase'
if ! why=$(git push --quiet --force-with-lease="refs/heads/$branch:$head" origin "$new:refs/heads/$branch" 2>&1); then
    if [ "$(git rev-parse HEAD)" = "$new" ] && [ "$(git symbolic-ref -q HEAD)" = "refs/heads/$branch" ]; then
        run 'restore the branch after the refused push' git reset --keep "$head"
    fi
    fail "cannot push $branch with a lease on $head" "$why"
fi
printf '@@rebased %s %s %s %s %s\n%s\n' "$base" "$head" "$new" "$count" "$default" "$merged"

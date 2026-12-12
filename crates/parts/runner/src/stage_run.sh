checkout=$1
path=$2
target=$3
command=$4
limit=$5
check=$6
identity=$7
case "$target" in
    *[!0-9A-Fa-f]*) fail 'the pull request head must be a commit ID' ;;
esac
[ ! -L "$path" ] && [ ! -d "$path/.git" ] || fail 'the stage path must be a linked worktree'
exclude_worktrees "$checkout" "$(dirname "$path")"
if worktree_of "$checkout" "$path"; then
    if git -C "$path" symbolic-ref -q HEAD >/dev/null; then fail 'the stage worktree is on a branch'; fi
    gitdir=$(git -C "$path" rev-parse --absolute-git-dir) || fail 'cannot read stage worktree metadata'
    begin_command stage-run "$identity"
else
    [ ! -e "$path" ] || fail 'the stage path is not a worktree of the project'
    gitdir=
fi
if [ -z "$target" ]; then
    run 'fetch the default branch' git -C "$checkout" fetch --quiet origin
    default_branch "$checkout"
    target=origin/$default
elif ! git -C "$checkout" cat-file -e "$target^{commit}" 2>/dev/null; then
    run 'fetch the pull request head' git -C "$checkout" fetch --quiet origin "$target"
fi
commit=$(git -C "$checkout" rev-parse --verify --end-of-options "$target^{commit}") || fail 'cannot resolve the command revision'
if [ -z "$gitdir" ]; then
    run 'create the stage worktree' git -C "$checkout" worktree add --quiet --detach "$path" "$commit"
    gitdir=$(git -C "$path" rev-parse --absolute-git-dir) || fail 'cannot read stage worktree metadata'
    begin_command stage-run "$identity"
fi
cd "$path" || fail 'cannot enter the stage worktree'
run 'check out the command revision' git checkout --quiet --detach --force "$commit"
run 'clean the stage worktree' git clean -fdq
export TEMET_WORK_COMMIT="$commit"
run_command

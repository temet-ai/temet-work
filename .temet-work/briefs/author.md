Each test costs its crate about 10 ms of CI's 15 s budget, so add as few as the checks need. Put a new check in the existing test of that behaviour as an assertion where one exists, write cases that differ only in their inputs as one test over a list of cases, and build fixtures through the helpers the test file already has. A crate over the budget is brought back under it by combining tests, never by raising the limit.

When a pull request conflicts with the branch it merges into, rebase onto that branch, then push your branch with `git push --force-with-lease`.

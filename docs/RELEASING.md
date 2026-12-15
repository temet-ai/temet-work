# Releasing temet-work

## Version and artifacts

One workspace SemVer version, in the root `Cargo.toml`. The first release is
`0.1.0-alpha.1`, and the last number goes up for each alpha. The desktop app has a version
of its own in `app/Cargo.toml` and is not in the archives. Commit the version and both
lockfiles together. An annotated `v<version>` tag on `main` of `temet-ai/temet-work`
runs `.github/workflows/release.yml`: it refuses a tag that disagrees with Cargo, tests,
builds each target, checks both `temet-work --version` and `temet-workd --version`,
publishes a GitHub release with SHA-256 checksums, and commits the formula to the Homebrew
tap. Alpha releases are prereleases.
Never move a released tag or replace its assets. Publish the next version instead.

Targets: macOS Apple Silicon and Intel, Linux arm64 and x64 (glibc, built on Ubuntu
22.04, so glibc 2.35 or later). Each archive holds `temet-work`, `temet-workd`,
`LICENSE` and `THIRD-PARTY-NOTICES.md`. Not built: Windows (WSL2 meanwhile), older glibc, other
architectures. macOS binaries are unsigned; Homebrew and mise are the supported routes.

## Distribution

The source is public at [`temet-ai/temet-work`](https://github.com/temet-ai/temet-work), and its
releases are the one source for package managers. It is developed in the open in that
repository: there is no private copy and no export step. Every commit is public. The commit hooks check staged paths,
added lines and the commit message against your private word list.

Before a release, run `scripts/scan-public` with that list in
`~/.config/dev/private-words.txt` or point `PRIVATE_WORDS` at it. The check reads the
committed tree, so commit any fixes on the branch before checking it. Give a revision
to check another tree without checking it out. Run `scripts/scan-public --history` to
include earlier changes and commit messages. Each finding names a commit, file, line
and kind. Line zero marks a filename. Keep the matched text private. Remove personal
details from tracked files and rotate any exposed credentials. Record how each
historical finding was handled without rewriting history.

Homebrew: the tap `temet-ai/homebrew-temet-work` holds `Formula/temet-work.rb`, rendered from a
release's `checksums.txt` by `scripts/render-homebrew-formula` and committed by the release
workflow's `update-tap` job (`scripts/update-tap`). Install docs always give
the full name, `brew install temet-ai/temet-work/temet-work`: a formula or cask elsewhere with
the same short name wins over a tap for `brew install temet-work`.

mise:

```toml
[tools]
"github:temet-ai/temet-work" = { version = "latest", prerelease = true, minimum_release_age = "0s" }
```

`prerelease = true` because alphas are prereleases; `minimum_release_age = "0s"` because
mise otherwise holds a new GitHub release for 24 hours.

## Prepare the release

These steps go in one pull request, reviewed and merged like any other change.

1. Set the version under `[workspace.package]` in `Cargo.toml`. Run `cargo metadata
   --format-version 1` and the same with `--manifest-path app/Cargo.toml`, so that both
   lockfiles hold it and no other package changes.
2. Run `scripts/notices`.
3. Update [the changelog](../CHANGELOG.md) with the user-visible changes from pull requests
   merged since the last tag, under the new version and its date.
4. Run `scripts/test-release`, which checks the packaging, the formula and the tap update
   against stand-ins, with no network.
5. Run `scripts/check-changed`. A version change checks the whole workspace.
6. Commit, then run `scripts/scan-public --history` (above).

## Publish it

Publishing needs a person's credentials, so the maintainer does these steps after the pull
request merges.

1. Once, before the first release: create the public repository
   `temet-ai/homebrew-temet-work` with a first commit on its default branch, such as a
   README, and no formula. Make a fine-grained token with Contents read and write on that
   repository alone, and store it as the Actions secret `HOMEBREW_TAP_TOKEN` of
   `temet-ai/temet-work`. The workflow needs no other credential.

   ```sh
   gh repo create temet-ai/homebrew-temet-work --public --add-readme
   gh secret set HOMEBREW_TAP_TOKEN -R temet-ai/temet-work
   ```

2. Tag the pull request's merge commit, with your own credentials: a tag pushed with a
   workflow's `GITHUB_TOKEN` starts no workflow.

   ```sh
   version=0.1.0-alpha.1
   sha=$(gh pr view PR -R temet-ai/temet-work --json mergeCommit -q .mergeCommit.oid)
   git fetch origin
   git merge-base --is-ancestor "$sha" origin/main && git ls-remote --tags origin "v$version"
   git tag -a "v$version" -m "temet-work $version" "$sha"
   git push origin "v$version"
   ```

   `git ls-remote` must print nothing. If the tag is already there, check that it is
   annotated and points at the same commit, and go on with the run it started.
3. Wait for the Release workflow, then look at what it published: a prerelease with four
   archives and `checksums.txt`.

   ```sh
   gh run list -R temet-ai/temet-work --workflow release.yml
   gh release view "v$version" -R temet-ai/temet-work --json isPrerelease,isDraft,assets,url
   gh release download "v$version" -R temet-ai/temet-work --dir "$(mktemp -d)"
   ```

   In that folder `shasum -a 256 -c checksums.txt` passes, and `tar -tzf` lists the two
   programs, `LICENSE` and `THIRD-PARTY-NOTICES.md` in each archive.
4. Match the commit that the `update-tap` job prints to `Formula/temet-work.rb` in the tap's
   history, and its four SHA-256 digests to `checksums.txt`. When only this job failed, fix
   the cause and run `gh run rerun RUN --failed`: it uses the same assets and, when the
   formula is already in the tap, prints its commit and pushes nothing.

When a job before `publish` fails for a reason in the code, fix it in a new version. Rerun a
failed job only when its cause was outside the code, such as a runner or the network.

## Test an install when someone needs it

A release does not wait for an install test on a clean machine or a new account, on any
system. The release workflow builds each target and runs both programs with `--version`, and
`scripts/test-release` checks the packaging and the formula. Run one of the tests below when
someone starts to use that system or reports that an install fails there. Use a system with no
temet-work, checkout or Rust, and leave host names and credentials out of what you record.

On a Mac, make a new user and give it a Homebrew of its own, because a new user still sees
the programs of a Homebrew another user installed. As that user:

```sh
git clone --depth 1 https://github.com/Homebrew/brew ~/homebrew
env -i HOME="$HOME" USER="$USER" TERM=xterm PATH="$HOME/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin" /bin/sh
command -v temet-work; command -v temet-workd          # prints nothing
brew install temet-ai/temet-work/temet-work
command -v temet-work; command -v temet-workd
temet-work --version; temet-workd --version
ls "$(brew --prefix temet-ai/temet-work/temet-work)"   # LICENSE and THIRD-PARTY-NOTICES.md
```

Remove the user and its home folder afterwards, also when the test failed.

On Linux, start `docker run --rm -it ubuntu:24.04` and run:

```sh
apt-get update && apt-get install -y curl ca-certificates
curl -fsSL https://mise.run | sh
export PATH="$HOME/.local/bin:$PATH"
mkdir /try && cd /try
cat > mise.toml <<'TOML'
[tools]
"github:temet-ai/temet-work" = { version = "latest", prerelease = true, minimum_release_age = "0s" }
TOML
mise trust && mise install
mise exec -- sh -c 'command -v temet-work; command -v temet-workd; temet-work --version; temet-workd --version'
ls "$(mise where github:temet-ai/temet-work)"          # LICENSE and THIRD-PARTY-NOTICES.md
```

Each version line starts with the released version, followed by the build's commit.

# Extending temet-work from outside the repository

This document records how someone outside this repository adds a tracker, a runner, an
agent runtime or a check, and why. Inside the repository a service is a crate
(`docs/architecture.md`).

## What was decided on 26 November 2026

Both transports from the start, not the recommendation below: trackers and the parsing half
of checks are WebAssembly components, with network hosts, paths, time and memory enforced
by the runtime; runners and agent runtimes are subprocesses speaking JSON-RPC lines over
stdio. One contract per part, the install preview, grants, `acts`, the conformance tests
and discovery are as recommended below. What this costs:

- two transports and two bridges to build and test now;
- a Python author cannot write a tracker until componentize-py supports WASI 0.3;
- Wasmtime is a heavy dependency, so it lives only in the crates that load Wasm
  extensions, each behind its own feature.

The sources were fetched on 26 November 2026. The page reader summarised each page through
a small model, so quotes here are its extracts, not raw page text.

## What other systems do

| System | Contract and versions | Permissions | Testing and install |
|---|---|---|---|
| [Zed extensions](https://zed.dev/docs/extensions/developing-extensions) | WIT files per API version (`since_v0.0.1` to `since_v0.8.0`, [source](https://github.com/zed-industries/zed/tree/main/crates/extension_api/wit)); code compiles to `wasm32-wasip2`. A language server extension returns a `Command` and Zed starts it ([languages](https://zed.dev/docs/extensions/languages)). | `process:exec`, `download_file`, `npm:install`, narrowed by the user in `granted_extension_capabilities` ([capabilities](https://zed.dev/docs/extensions/capabilities)). | A pull request to one registry repository, reviewed by Zed ([publishing](https://zed.dev/docs/extensions/publishing/publishing-guide)). |
| [WASI 0.3](https://bytecodealliance.org/articles/WASI-0.3) | Async functions, `stream<T>` and `future<T>` in the component model; announced 11 June 2026. Wasmtime 46 is slated to run it by default; jco supports it; Python bindings for async are still in progress ([componentize-py](https://github.com/bytecodealliance/componentize-py)). | Nothing is reachable unless the host grants it. | |
| [Extism](https://extism.org/docs/concepts/manifest) | A manifest names the Wasm file and its hash. | `allowed_hosts`, `allowed_paths`, memory limits and `timeout_ms`, enforced by the runtime. | No way to test a plugin found in its docs. |
| [Zellij plugins](https://zellij.dev/documentation/plugin-api-permissions) | | 17 permission kinds, requested in `load()` and granted by the user at a prompt. | |
| [Nushell plugins](https://www.nushell.sh/contributor-book/plugin_protocol_reference.html) | A subprocess over stdio, JSON or msgpack. Both sides send `Hello` with a semver version and a feature list; unknown features are ignored; new fields have defaults. | None: it runs as the user. | |
| [MCP 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28/changelog) | No session or handshake: each request carries its version and capabilities in `_meta`; `server/discover` advertises versions and identity; results carry `resultType`; a deprecation window of at least 12 months. | None in the protocol. | |
| [Terraform](https://developer.hashicorp.com/terraform/plugin/terraform-plugin-protocol) | gRPC; a major version is a compatibility boundary, a minor one adds. A release declares `protocol_versions` in a registry manifest ([publishing](https://developer.hashicorp.com/terraform/registry/providers/publishing)). | None. | A registry picks a release the CLI can run. |
| ask-kit kits | A folder with `ask-kit.toml`; any language. | None: a kit "runs as you". Calls that change things are listed in `acts` and held back unless a change was asked for. | `ask-kit kit install owner/repo` previews what the kit reaches, changes and runs; a bench of real questions ships with the kit; a GitHub topic is the gallery. |
| Herdr mods | A folder with `mod.json`; the host rewrites the type files on every start. | Stated at install: network, programs, files outside the folder. | `herdr-app check <mod>` loads a mod without the app; an invalid file keeps the last good version and writes the reason to `<name>.error`. |

## Recommendation

This section is the proposal of 26 November 2026, before anything was built. "The contracts",
"The subprocess bridge", "Manifests and grants" and "Confinement on Linux" below say what
exists. Installing from a repository, the gallery topic, checks as extensions, WebAssembly and
the author kits do not exist yet.

Runners and agent runtimes start terminals and processes, and checks run commands, so a
WebAssembly sandbox would protect nothing for them; Zed's own language servers are started
by Zed, not by the Wasm code. A tracker is the one kind that is mostly network calls, and
the only kind where Wasm adds real enforcement. WASI 0.3 is ready for Rust and nearly
ready for TypeScript, and not yet for Python.

1. **One contract per part, independent of transport.** The part crate's Rust types
   are the source. The build writes `schema/<part>/v<major>.json` from them, and later
   WIT in Zed's per-version layout.
2. **One transport now:** a subprocess speaking stateless JSON-RPC lines over stdio, shaped
   after MCP 2026-07-28: version and capabilities in each request's `_meta`, a
   `discover` method, a features list, unknown features ignored, new fields defaulted.
   Each part has its own major version.
3. **WebAssembly later,** as a second transport for trackers and for the parsing half of
   checks (the host runs the declared command; the component reads its output), once
   Python can build WASI 0.3 components.

| Kind | Now | Later | Typical grants |
|---|---|---|---|
| Tracker | subprocess | Wasm component | network hosts, one secret |
| Runner | subprocess | subprocess | running the terminal program |
| Agent runtime | subprocess | subprocess | running the agent program, paths to the work folder |
| Check | subprocess | Wasm for parsing | running the declared command |

**Permissions.** The manifest declares network hosts, commands with argument patterns,
paths, and secrets by name; a secret is passed per call. Installing shows them, and the
user can narrow them in config. Calls that change something are listed in `acts` and held
back in read-only runs. A subprocess runs as the user: the host passes only the granted
secrets and environment and sets the folder, and confines it further only where the
operating system allows (Landlock on Linux). The docs say so plainly. This is built
("Manifests and grants").

**The same contract tests.** A `temet-work-conformance` crate runs each part's contract
tests against any service: in process for services in this repository, and through the
subprocess bridge for an outside extension. `temet-work ext test ./my-ext` runs them
against recorded fixtures with no daemon and no live service, the way `herdr-app check`
works.

**Install and discovery.** What exists is `temet-work ext install PATH` for a folder on this
machine (`docs/commands.md`): it shows what the manifest asks for and adds the extension to the
machine file, and copies nothing. The proposal went further, and this part is not built:
`temet-work ext install owner/repo[/subdir]` would fetch a repository into
`~/.config/temet-work/ext/<id>/`, with the GitHub topic `temet-work-ext` as the gallery, and an
update whose major version the host does not speak would leave the last good version in place.

**What an author writes** is a program and its `temet-ext.toml` ("Manifests and grants"). A
call and its answer look like this.

The params and the result are the tracker's `wire::Request::Issues` and
`wire::Reply::Issues` ("The contracts", below); the envelope is the bridge's.

```json
→ {"jsonrpc":"2.0","id":7,"method":"tracker.issues","params":{"project":"ENG","_meta":{"protocol":"tracker/1.1"}}}
← {"jsonrpc":"2.0","id":7,"result":[{"key":"ENG-41","title":"…","body":"","milestone":null,"depends_on":[],"order":41,"closed":false}]}
```

An author answers these lines in any language. Not built: a `serve` helper for Rust, which would
take the trait the services in this repository implement, and generated types with the same
helper for TypeScript and Python.

**What it costs.** A subprocess is held to its grants only as far as the operating system
allows: on Linux with Landlock its paths and programs, and nothing on macOS ("Confinement on
Linux"). A WebAssembly tracker would be held to its hosts too. The author kits would have to
follow the generated schemas.

## The contracts

Built for issue #80. Each of the four families an outside adapter serves has one contract,
written as Rust types in its own crate and as JSON Schema generated from them:

| Family | Wire types | Schema |
|---|---|---|
| tracker | `crates/parts/tracker/src/wire.rs` | `schema/tracker/v1.json` |
| code host | `crates/parts/codehost/src/wire.rs` | `schema/codehost/v1.json` |
| runner | `crates/parts/runner/src/wire.rs` | `schema/runner/v1.json` |
| runtime (harness) | `crates/parts/harness/src/wire.rs` | `schema/harness/v1.json` |

Each `wire` module holds a `Request` enum with one variant for each trait method that can
cross a process boundary, tagged by the method's name as the trait spells it
(`{"method": "issues", "params": {"project": "ENG"}}`); a `Reply` enum with that method's
answer (`{"method": "issues", "result": [...]}`); the family's error type; `MAJOR` and
`MINOR`; and `IN_PROCESS`, the trait methods that stay in the host's process, such as an
adapter's id. The JSON-RPC method string, `tracker.issues`, is the transport's to build.
Each module also has `answer`, which calls the family's trait with a request and gives the
reply: the adapter's side of a bridge. It matches every request and field, so a trait
signature that changes does not compile until its wire types change with it.
The schema document records the family, its `"version"` as `MAJOR.MINOR`, the methods kept
in process, and the request, reply and error, each type defined once under `$defs`.

Each family has its own version. A change is major when it removes or renames a method,
removes or renames a field, makes a field required that was not, or changes a field's type.
Adding a method or an optional field is minor, and so is any other difference, such as a
changed description. Adding a method is minor because a host does not call a method newer
than the version an extension declares. `temet_work_conformance::schema::compare` decides,
following each `$ref`, so renaming a type with no change to its fields is no change.

After a change to a family's types, write its schema again with

```sh
TEMET_WORK_WRITE_SCHEMA=1 cargo nextest run -p temet-work-conformance -E 'binary(schema)'
```

It writes only when the version follows the rule. A major change needs `MAJOR` raised,
which writes a new file, `v<MAJOR>.json`, beside the old one, which stays as the previous
major's contract; a minor change needs `MINOR` raised. Without the switch the same test
fails when a committed schema differs from what the types make, and says whether the
change is major or minor.

The checks an adapter must pass are in `temet-work-conformance` (`crates/conformance`),
which depends on the core and the four family crates only, so a bridge to an outside
adapter can run them through the bridge. Its tests run them against every adapter in this
repository.

### Running the contracts against the real services

`crates/conformance/tests/live.rs` runs each family's contract against the real services.
It runs only with the `live` feature and the sandbox off:

```sh
TEMET_WORK_SANDBOX= cargo nextest run -p temet-work-conformance --features live --run-ignored only
```

Add `-E 'test(herdr)'` (or `github`, `jira`, `gitlab`, `tmux`, `claude`) to run one service.
Every live run only reads, except the herdr run, which starts terminals and removes them
again, and the Claude Code run, which makes one small model call with the machine's login.

- The GitHub run reads the public repository temet-ai/radar through its REST API, with
  `GITHUB_TOKEN` if it is set.
- The Jira run reads the project that `JIRA_CONTRACT_PROJECT` names, signed in with
  `JIRA_URL`, `JIRA_USER` and `JIRA_TOKEN`.
- The GitLab run needs `glab` signed in, and reads the project that
  `GITLAB_CONTRACT_PROJECT` names by its full path, which must have open issues and an
  active milestone.
- The herdr run starts terminals labelled `owner=temet-work` on the local herdr-core and
  removes them. `TEMET_WORK_CONTRACT_MACHINE` names a machine added to the core with
  `hc machine add`, to start one there too.

WIT is not generated yet. The Rust types stay the source, and WIT will be written later
from the same `wire` types or from the JSON Schema they make, in Zed's per-version layout.
The wire types use only records, tagged variants, options, lists, strings, integers,
booleans and maps of strings, which map to WIT directly. Making WIT the source would put
the adapters in this repository, which implement Rust traits, behind a code generator,
while the subprocess bridges speak JSON first.

## The subprocess bridge

Built for issue #81, in `crates/services/bridge`, and for trackers in issue #82. A runtime, a
runner or a tracker from outside the repository is a program that the machine file names in
an `[[extension]]` (`docs/configuration.md`, "Runtimes, runners and trackers from outside the
repository"). The daemon
starts it once and keeps it running, and speaks JSON-RPC 2.0 to it, one message per line on
its standard input and output. The program exits at the end of its input.

Each request's method is the family's name and the wire method, joined by a dot, as the
family's `Request` tags it:

| Family | Methods |
|---|---|
| any | `discover` |
| runtime (`harness`) | `harness.program`, `harness.takes`, `harness.takes_session_id`, `harness.trust`, `harness.trust_program`, `harness.resume_program`, `harness.has_session`, `harness.has_session_program`, `harness.usage`, `harness.usage_program`, `harness.found_session_id` |
| runner | `runner.start`, `runner.exec`, `runner.send`, `runner.enter`, `runner.screen`, `runner.status`, `runner.stop`, `runner.follow`, `runner.updates`, `runner.listed`, `runner.latest`, `runner.problem`, `runner.following` |
| tracker | `tracker.issues`, `tracker.milestones`, `tracker.closed`, `tracker.issue`, `tracker.comment`, `tracker.post_comment`, `tracker.find_comments`, `tracker.edit_comment`, `tracker.close`, `tracker.reopen`, `tracker.retitle`, `tracker.block`, `tracker.plan_block`, `tracker.unblock`, `tracker.add_labels`, `tracker.edit_lines`, `tracker.create`, `tracker.open`, `tracker.address`, `tracker.issue_address` |

`tracker.issue`, one issue open or closed, came in tracker 1.1; the bridge does not ask it
of an extension that speaks tracker 1.0, and that extension's issues closed before the
daemon started cannot take history moved in. `tracker.block`, which links an issue as
blocked by another, came in tracker 1.2; the bridge does not ask it of an extension that
speaks an older one, and answers that the extension cannot link issues.

Tracker 1.10 adds four calls. Each takes `project` and `key`. The bridge returns
`NotOffered` without a call when the extension announces an earlier minor version.

| Method | Additional parameters | Result |
|---|---|---|
| `tracker.add_labels` | `labels`, an array of names to add while preserving existing labels | empty |
| `tracker.plan_block` | `on`, the blocker key or qualified reference | true only for a newly created link, false for an existing one |
| `tracker.unblock` | `on`, the same reference | empty, including when already absent |
| `tracker.edit_lines` | `edit` with `add` and `remove` arrays of complete `Related: ` or `Depends on ` lines; from 1.11, optional `reject_existing` lines | empty |

Tracker 1.11 adds `reject_existing` to `edit`. Read the document afresh and, if it already
contains any line named there, change nothing and answer an `Other` error. The daemon names
every line it adds, so that a line a person wrote since its last read is never taken for
its own. It refuses to add a line through an extension that announces 1.10, without a call
and with `NotOffered`; removing lines still works there.

Tracker 1.12 adds three calls for a comment that is edited in place. Each takes `project`
and `key`, and the bridge returns `NotOffered` without a call for an earlier minor version.

| Method | Additional parameters | Result |
|---|---|---|
| `tracker.post_comment` | `text` | the new comment's id, a string |
| `tracker.find_comments` | `marker`, a whole line; optional `id` | an array of `{"id", "text"}` |
| `tracker.edit_comment` | `id`, and `text` to put in place of the whole comment | empty |

`tracker.find_comments` gives the comments its own account wrote that have `marker` as a
line, or only the one with `id` when it is given. Answer with an error when some comments
could not be read, because the daemon writes a new comment when the list is empty.
`tracker.edit_comment` answers `NotFound` for a comment that is gone.

Tracker 1.13 adds `tracker.open` and an optional `number` on each milestone. `tracker.open`
takes `project` and a `draft` with a `title`, a `body`, optional `labels` and an optional
`milestone` of a `title` and a `number`. File the issue with its labels and milestone in one
step, and answer with the issue and the labels and milestone it got. When you cannot set one
of them, file nothing and answer `NotOffered`. The daemon uses it for an issue a schedule
opens. An extension that announces an earlier version is still asked with `tracker.create`
for an issue that has neither labels nor a milestone, and the daemon refuses the others
without a call. A milestone's `number` must be unique among those the project's issues can take.

Apply line changes to the current document, preserving unrelated text and rich
content. Skip existing additions. Report conflicts so the daemon can read again.
An unsupported operation returns `NotOffered` with the operation name. The
in-process `plan_issue` read keeps any rich document local to the adapter.

The bridge does not call `harness.usage`, `harness.usage_program` or
`harness.found_session_id` yet, so a bridged runtime has no usage reader and no finder of a
session's id; an extension may answer them, and nothing asks.

The params are the `params` of the family's `Request` for that method, and the answer's
`result` is the `result` of its `Reply`; both are in `schema/<family>/v1.json`, so a
renamed method or field is a major change there. Each request's params also carry `_meta`
with the protocol the host speaks (`harness/1.0`) and the features it uses. A failure is a
JSON-RPC error whose `data` is the family's error type (`RunnerError` for a runner,
`TrackerError` for a tracker, such as `{"NotFound": "no issue 12"}`; a string for a
runtime). Requests are stateless: there is no handshake.

`discover` comes first and answers `{"family": "harness", "protocol": "harness/1.0",
"features": [...]}`. Unknown fields and features are ignored and missing ones take their
defaults. An extension of the other family, or of a major version the build does not
speak, is refused at the daemon's start with a line naming both versions. A runtime
extension is then asked what it takes (`harness.takes`), and that answer is the one the
build reports for its id.

A runtime that handles scheduled sessions advertises `schedule_program`
in `features` and speaks at least `harness/1.14`. The host calls
`harness.schedule_program` with the working folder and filled brief,
without an issue or role. Older runtimes can still handle ordinary launches.

The runner contract has no notifications, so a bridged runner's feed is pulled: once the
runner part follows it, a thread of the bridge asks for `runner.updates`, `runner.listed`,
`runner.problem` and `runner.following` every 250 ms and wakes the part when there is news.
When the program exits, each terminal it started and did not end is reported lost, and the
feed reads as not following, with a problem saying so; the poll does not start the program
again. The runner part's next `follow`, which it retries with a growing wait, starts it. A
runtime's program, or a runner's on any other call, is started again at the next call,
including a call that finds it exited before its reader saw the end of its output. A line on its standard output that is not
JSON-RPC is skipped and named on the daemon's standard error. A call waits 10 seconds for
its answer, `runner.send` a minute, and `runner.exec` two minutes, or its own limit plus 10
seconds when the runner part gives one.

Runner 1.3 adds `runner.status`, which takes `terminal` and answers `{"status", "turns"}`:
the terminal's status, read when the request comes, and its count of finished turns or null.
Answer with an error when the terminal cannot be read now, not with what it last
reported. The daemon asks it about a turn that tests an account paused at its usage limit.
Without an answer, or without a count, the account stays paused until that turn ends. The
bridge does not ask it of an extension that announces an earlier minor version, and answers
`NotBuilt` itself, so there too the account stays paused until the turn ends.

A tracker's calls wait on its program, so the tracker part runs them on a thread of the
daemon's pool. The part reads a project's addresses on the daemon's loop, so the bridge never
calls the program for them there: the first `tracker.issues` or `tracker.milestones` of a
project also asks `tracker.address` and `tracker.issue_address`, on the pool, and the bridge
keeps both answers. Until then the project has no issue address. A tracker's token is named
in its `[[extension]]` as `secret = "env:NAME"` or `"file:PATH"`, and read again at each
call, so a new token needs no restart. Its value goes in that one request's `_meta.secret`;
it is not in the program's environment, and a recording of the calls leaves `_meta` out.
Wherever the program's answer or error holds the value, the bridge puts `[secret]` in its
place before anything reads it, so it reaches no issue, event, problem or notice. A token
the program sends back in another form, such as base64, is not found.

The examples are `tests/ext/runtime/nobby`, `tests/ext/runner/colon` and
`tests/ext/tracker/clacks`, in Python with the standard library only. `nobby` takes flags that make it misbehave, for the tests:
`--drop-model` fails the contract, `--protocol harness/2.0` is refused, `--extra` adds
unknown fields and features, `--fail-program` answers `harness.program` with an error,
`--noise` writes a line that is not JSON-RPC before each answer, and `--exit-after N` exits
after N calls. `clacks` serves its projects from a JSON file, `tests/ext/tracker/watch.json`
beside it held in memory, or the file `--file PATH` names, written back after each change.
Its other flags are for the tests too: `--secret VALUE` refuses every call whose
`_meta.secret` differs, `--leak` puts the secret it was sent in an issue's title and its
refusals, `--exit-after N` exits after N calls, `--print-env` lists one issue whose title is
the names of its environment's variables, and `--drop-milestones` lists none, which fails the
contract. `temet-work ext test PROGRAM [ARG...]` runs the family's checks from
`temet-work-conformance` through the bridge; a tracker takes `--project NAME`,
`--writable KEY` and `--secret REF` before the program (`docs/commands.md`).
Each example has a `temet-ext.toml` beside it, and `ext test` takes that or its folder in place of
the program. `crates/conformance/tests/bridge.rs` runs them against the three examples and checks every
line they exchange against the committed schema.

Not built yet: a usage reader for a bridged runtime, which has none, as Gemini CLI,
opencode and Antigravity CLI have none.

### Manifests and grants

Built for issue #83, in `bridge::manifest` and `bridge::launch`. An extension says what it is
and what it needs in `temet-ext.toml`, in the folder of its program:

```toml
id = "clacks"                     # a plain name
version = "0.1.0"                 # its own version
family = "tracker"                # runtime, runner or tracker
protocol = "tracker/1.13"         # the contract it speaks, as discover answers it
run = ["clacks", "--quiet"]       # a file in this folder, and its arguments
acts = ["tracker.comment", "tracker.close"]  # its calls that change something

[grants]
net = ["clacks.invalid"]                  # hosts, or *.clacks.invalid
commands = [["git", "fetch", "*"]]        # programs it starts, with their arguments
read = ["./watch.json", "~/.config/clacks"]
write = ["~/.local/state/clacks"]         # read too
env = ["CLACKS_REGION"]                   # variables of the daemon's
secrets = ["CLACKS_TOKEN"]                # sent with each call, never a variable
```

This differs from the sketch under "Recommendation": one entry of the machine file is one
family, so `family` and `protocol` take the place of `kinds` and `protocol_versions`, and
`acts` is not under `[grants]`, because it takes nothing from the daemon.

The manifest is refused when it does not parse, has a key this list lacks, is over 64 KiB, has
a character a terminal does not show, names a family the build has no bridge for, or speaks
another major version. `acts` takes the contract's own method names. A name it does not have is
refused, unless the manifest speaks a newer minor version than the build. `run` names a file
that is still in the manifest's folder once its links are followed.

A path is whole (`/srv/clacks`), under the home folder (`~/NAME`), beside the manifest
(`./NAME`) or `{folder}`, the folder a call is about. It has no `..`. The root, the home folder
and any folder that holds the home folder are refused. In `commands`, the first word is a name
on the program's `PATH` or a path, and `*` stands for any one argument, or for any number of
them at the end. A list has at most 64 items and a command at most 32 words.

The machine file grants each item by name. What it does not grant the program does not get. It
may grant part of what the manifest asks for: a path under one asked for, one host of
`*.clacks.invalid`, a command with its arguments filled in, or a `read` of something asked for in
`write`. A grant the manifest does not ask for is refused. Paths are compared after their links
are followed, and the followed path is the one granted, so a link out of a folder that was
asked for is not part of it. Each granted path has to be there. At each start of the program the
paths are followed again, and one that now leads elsewhere stops the start. The machine file may
add to `acts` and cannot take from it.

The program starts with these and nothing else:

| Given | What |
|---|---|
| Variables | `PATH=/usr/local/bin:/usr/bin:/bin` and `LANG=C.UTF-8`, the same on every machine, and each granted variable with the daemon's value when it has one. Granting `PATH` or `LANG` gives the daemon's instead. `HOME` is not set unless it is granted. No `TEMET_WORK_*` variable can be. |
| Secrets | `_meta.secrets`, an object of the granted secrets by name, in each call but `discover`. A manifest that asks for one secret gets it as `_meta.secret` as well. Each is read at each call from a variable or from a plain file of at most 64 KiB that only its owner may read. A call whose secret cannot be read is not sent. The values are taken out of the answer, or the error, of every family, so a runtime that puts a granted secret in a program it returns, as a variable or an argument, has `[secret]` there instead. Such a runtime has to let the agent's program find its own credential. |
| Folder | The manifest's folder. A runtime's call about a folder on this machine (`program`, `schedule_program`, `resume_program`, `trust`, `trust_program`, `has_session`, `has_session_program`) starts a program of its own in that folder, which ends after the answer. A folder that is on another machine is only named in the call. A runner holds its terminals, so it is one program, and a tracker's calls are about no folder. |

### Confinement on Linux

On a kernel with Landlock, a program with a manifest is held to its grants
(`bridge::confine`), and so is every program it starts:

| It may | Which files |
|---|---|
| Start | Its own file, each program in the granted `commands`, the interpreter the first line of each names (found through `env` on its `PATH`) and the loader a compiled one names. Nothing else, so no file of a granted folder can be started. |
| Read | Those files, the granted `read` and `write` paths, the shared library folders (`/lib`, `/lib32`, `/lib64`, `/usr/lib`, `/usr/lib32`, `/usr/lib64`, `/usr/local/lib`, `/usr/local/lib64`), `/etc/ld.so.cache`, `/etc/localtime`, `/usr/share/zoneinfo` and `/dev/urandom`. |
| Read, with a host granted | `/etc/resolv.conf`, `/etc/hosts`, `/etc/host.conf`, `/etc/nsswitch.conf`, `/etc/gai.conf`, `/etc/services`, and the public certificates: `/etc/ssl/certs`, `/etc/ssl/cert.pem`, `/etc/ssl/ca-bundle.pem`, `/etc/ssl/openssl.cnf`, `/etc/pki/tls/certs`, `/etc/pki/tls/cert.pem`, `/etc/pki/ca-trust/extracted`, `/etc/ca-certificates/extracted`, `/usr/share/ca-certificates`, `/usr/local/share/ca-certificates`. |
| Change | The granted `write` paths and `/dev/null`. |
| Connect or listen over TCP | Only with a host granted, on Linux 6.7 and later. An older kernel refuses no TCP. |

The other files beside the manifest are not readable unless `read` lists them, and neither are
`/proc`, `/etc/ssl/private`, the home folder or the daemon's configuration. A granted path may
not be, hold or be in temet-work's configuration folder (`~/.config/temet-work`), and may not be
or hold the machine file in use, wherever `--config` puts it. This is checked on every system. On NixOS the libraries are in `/nix/store`,
which the manifest has to ask for. A granted command that starts helpers of its own, as `git`
does, needs each helper in `commands` by its path.

What is shown and not enforced, on any system: which host the program reaches, UDP, the
arguments it gives a command, and Unix sockets. An interpreter it may start can run any script
it may read. A runner that starts agents itself passes its confinement on to them, so it needs
every path and program they need, and the programs the daemon runs through `runner.exec`, such
as `sh`, `git` and `temet-work`. The example runner asks only for `cat`, `true` and `false`,
which the runner contract has it start.

When the kernel has Landlock and a rule cannot be applied, such as a granted command that is not
installed, the program is not started. When the kernel lacks Landlock or has it turned off, and
on macOS, which has none, the program runs as you and can read, change, start and reach whatever
you can. Its variables, its secrets, its folder and `acts` are held to all the same. The daemon
writes on its standard error which of these holds, when it starts the program, and
`temet-work ext install` shows it before you agree.

### Read-only runs

A call in `acts` is not made for a read-only run: `temet-work mcp --allow read`
(`docs/commands.md`), a discussion session, `temet-work check`, and `temet-work ext test` of a
tracker without `--writable`. The refusal comes before the program is started or asked. The
daemon's own work, such as syncing issues and starting agents, is not a read-only run.

An extension named by `command` in the machine file, with no manifest, starts as before
(above), with no grants and no `acts`.

### One-shot harness calls

A harness speaking `harness/1.12` or later in major version 1 can include
`"one_shot:imp"` in its discovery features to offer `imp` as its default small
model. The model must match its `takes` patterns. Without the feature or on
an older protocol the daemon sends no prompt request.

The method `harness.one_shot` takes string fields `model` and `prompt` and returns
the final text as a JSON string. Run a single non-interactive request without
a terminal or tools. The bridge waits up to 30 seconds for the answer and accepts
up to 32 KiB of text. Treat the prompt and reply as private issue data.

## Still unknown

- Whether Wasmtime 46 shipped with WASI 0.3 on by default, and whether jco's default-on
  release is out.
- When componentize-py supports WASI 0.3 async.
- How Zellij stores grants, and how a host tests an Extism plugin.
- Confinement on macOS, which has no Landlock and whose sandbox has no public interface.
- Who builds and signs extension binaries.

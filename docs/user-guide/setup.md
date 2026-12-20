# Set it up

Paste this line into your own coding agent, such as Claude Code or Codex, on the machine that will run temet-work:

```text
Read https://github.com/temet-ai/temet-work/blob/main/docs/user-guide/setup.md, then set up temet-work for me.
```

The agent follows the steps below, which you can also follow by hand. They end with the daemon running and your project listed by `temet-work status`. The daemon starts held, which means that it takes no issue until you run `temet-work resume` yourself.

## What the agent asks and what it decides

Ask the person for these, together and before step 1:

- The repository to add, on GitHub or GitLab, and the folder its checkout is in or should go in. A throwaway repository is a good first one. Adding a project opens a pull request there.
- The coding agent that temet-work should run (`claude`, `codex`, `gemini`, `opencode` or `agy`), and the model.
- How many agent sessions may run at once, and which milestones temet-work may work on. On the default flow each issue uses at least five sessions on the person's own account.
- Permission for each program that has to be installed, and the database to use when neither Docker nor Podman runs here (step 3).

Leave these to the person:

- Signing in to GitHub or GitLab and to the coding agent, and anything that needs an administrator's password.
- Entering a database address that holds a password. Never print a token, a password or a database address, or ask for one in the chat.
- Reviewing and merging the pull request from step 5.
- Running `temet-work resume`. The daemon refuses it from an agent.

Decide the rest without asking: Homebrew or mise, ids, ports, one author at a time, and starting the daemon held. Say what you chose when you finish.

Each step says how to tell that it worked. On a machine that is partly set up, look for that first and skip a step that is already done. When a step fails, look up its message in [Troubleshooting](https://github.com/temet-ai/temet-work/blob/main/docs/user-guide/troubleshooting.md), fix it, and run the step again before going on.

## 1. Install what temet-work needs

Run each line and install what is missing:

```sh
git --version
hc --version
gh auth status
claude --version
```

- `hc` is herdr-core, the terminal server the agents run in. Install it with `curl -fsSL https://releases.herdr.dev/core/install.sh | sh`, which puts it in `~/.local/bin`.
- `gh` is [GitHub's command line](https://cli.github.com). The person signs in with `gh auth login`. A `GITHUB_TOKEN` set in one shell is not enough, because the daemon runs in another. Then run `gh auth setup-git`, so that `git` can clone and push over HTTPS with the same sign-in. For a project on GitLab use `glab` and `glab auth login` instead.
- `claude` is Claude Code. If the person chose another coding agent, run `codex --version`, `gemini --version`, `opencode --version` or `agy --version` instead. The person starts it once and signs in.

Then write the variables that temet-work needs to a file. Every later step reads it:

```sh
mkdir -p ~/.config/temet-work
cat > ~/.config/temet-work/env.sh <<'EOF'
export PATH="$HOME/.local/share/mise/shims:$HOME/.local/bin:$PATH"
[ -n "$XDG_RUNTIME_DIR" ] || export HC_TERMINAL_SOCKET="$HOME/.local/state/herdr-core/default/default.sock"
[ -n "$GITHUB_TOKEN$GH_TOKEN" ] || export GITHUB_TOKEN="$(gh auth token)"
EOF
. ~/.config/temet-work/env.sh
hc server start
hc ls
```

Leave out the `GITHUB_TOKEN` line when the project and its issues are on GitLab. The file holds no token: it asks `gh` for one each time it is read. If your shell forgets variables between commands, put `. ~/.config/temet-work/env.sh &&` before each command in the steps below.

It worked when `hc ls` prints a list, which may be empty, and no error. On Linux without systemd, as in a container, `hc server start` also prints `no systemd user manager here: the core ends with whatever started it`. herdr-core, and the daemon from step 7 that runs in it, can then stop when you log out or the container stops. Start both again after that, as step 7 says.

## 2. Install temet-work

On a Mac, or wherever Homebrew is installed:

```sh
brew install temet-ai/temet-work/temet-work
```

Otherwise, or when Homebrew cannot find the formula, use [mise](https://mise.jdx.dev), which works on a Mac too. If it is missing, install it with `curl -fsSL https://mise.run | sh`. Add this line under `[tools]` in `~/.config/mise/config.toml`, and make the file and the heading if they are not there:

```toml
[tools]
"github:temet-ai/temet-work" = { version = "latest", prerelease = true, minimum_release_age = "0s" }
```

```sh
mise install
```

Then, for either one:

```sh
command -v temet-work temet-workd
temet-work --version
temet-workd --version
```

It worked when both programs are found and print the same version and build.

## 3. Choose the database

temet-work keeps its state in PostgreSQL 19. When `docker info` or `podman info` succeeds, start a database in a container. This needs Bash and OpenSSL:

```sh
temet-work database start
```

If port 5432 is taken, add `--port 5544` or another free port.

When neither runs, use what the person chose: install Docker or Podman, or use a PostgreSQL 19 server, here or elsewhere. [PostgreSQL's download page](https://www.postgresql.org/download/) has the packages for each system. On a server, temet-work needs a database that its own role owns:

```sql
CREATE ROLE temet_work LOGIN PASSWORD '...';
CREATE DATABASE temet_work OWNER temet_work;
```

Put its address, `postgres://temet_work:PASSWORD@HOST:5432/temet_work`, in `DATABASE_URL` and run the command below. For a server the person manages, they do this in a terminal of their own. For one you installed, you do it, with a password you generate and never print.

```sh
temet-work database use "$DATABASE_URL"
```

Check either one:

```sh
temet-work database status
```

It worked when this prints the database's name and address and `answers`. The choice is saved in `~/.config/temet-work/database`, which only its owner can read.

## 4. Make the tables

```sh
temet-workd migrate
```

It worked when this prints `applied` and the names of the migrations, or `the database has every migration this build has`.

## 5. Add the project

Do this before you start the daemon. A running daemon takes a new project only from a person, so if `temet-work health` says that one already answers, ask the person to run the `add` command below in their own terminal.

In the project's checkout on this machine, run:

```sh
cd ~/src/watch
temet-work add --print
```

`--print` shows the two files it would write and changes nothing. The project gets one author and a group of its own, which takes every open issue. Its agent is the first one the machine file lists, or a new one on the first runtime signed in here. Change any of them with a flag, such as `--runtime claude --model sonnet --effort high` or `--group night`, and run it again without `--print`. The project's id is the last part of the repository's name, here `watch`, unless you give another with `--id`.

The project begins paused, so nothing starts on its issues until `temet-work start watch`. `add --start` starts it as it is added.

For a repository with no checkout here, give `github:OWNER/NAME` and `--path FOLDER` in place of the folder. To make a new private repository to try temet-work on, use `temet-work new github:OWNER/NAME --path FOLDER` with the flags you want. [Adding a project](https://github.com/temet-ai/temet-work/blob/main/docs/commands.md#adding-a-project) explains each flag.

It worked when the command prints `added project watch to` and the path of the machine file, `~/.config/temet-work/config.toml`. When the repository has no `.temet-work/config.toml`, the command also prints the address of a pull request that adds one. Give that address to the person to review and merge. You can go on before it merges, because until then the project runs on the defaults.

Next, put the person's limits in the machine file. Add the number of sessions at the end:

```toml
[[machine]]
id = "local"
sessions = 2
```

If they named milestones, add a line under the `[[group]]` that `add` wrote, with each title as the repository has it, first to last: `milestones = ["Hogswatch release", "Later"]`. Without that line the group takes every open issue of the project.

## 6. Check the setup

```sh
temet-work check
```

It worked when the last line is `Every value is true of this machine.` and the command exits 0. Otherwise it lists what to fix under `Not true of this machine:`, with the command that fixes it. Fix each line and run it again until it exits 0. For `gemini`, `opencode` and `agy` it cannot check the sign-in, so ask the person to confirm that they are signed in.

Before step 5 this command has no machine file to read and exits 2.

## 7. Start the daemon, held

Start it in a herdr-core terminal, where it keeps running after your session ends:

```sh
hc run --bg --name temet-workd --outlive-parent sh -c '. "$HOME/.config/temet-work/env.sh"; exec "$(command -v temet-workd)" --hold'
temet-work health --wait 30
```

The command reads `env.sh` itself, because a herdr-core terminal has herdr-core's variables and not those of your shell.

It worked when `health` prints `ok    temet-workd answers` and exits 0. In the desktop app, **Check setup** shows the same parts when the window has no board. If it does not, `hc read temet-workd` shows what the daemon printed.

After a restart of the machine, run `. ~/.config/temet-work/env.sh`, `hc server start` and these two commands again. [Run the daemon](https://github.com/temet-ai/temet-work/blob/main/docs/user-guide/install.md#run-the-daemon) covers systemd and a plain terminal.

## 8. See the project

```sh
temet-work status
```

It worked when the first line says `Held since` and the project is listed under `Projects`. With a database that `temet-work database start` did not make, `statement figures: not available` under `Database` is expected: only the cost of each database statement is missing.

```text
Held since 2026-12-15 07:29 UTC: no issue is taken and no investigation starts; ...
Projects
  watch: ankh-morpork/watch in github
```

Tell the person what you installed and chose, and give them:

- this output, with the path and the version of the daemon that is running, from the commands below;
- the address of the pull request from step 5, to review and merge;
- the command that lets temet-work start on their issues, for them to run in their own terminal:

```sh
. ~/.config/temet-work/env.sh && temet-work resume
```

These commands print the path and the version of the running daemon:

```sh
daemon=$(ps -ww -o args= -p "$(pgrep -n -x temet-workd)" | cut -d ' ' -f 1)
realpath "$daemon"
"$daemon" --version
```

[Your first issue](first-issue.md) says how to write an issue that temet-work can plan, and [Holding and stopping](holding-and-stopping.md) how to hold it again.

## Settings you can change later

- `~/.config/temet-work/config.toml` holds the projects, groups and agents. The daemon applies a change when you save the file. [Configuring temet-work](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#example-setups) has examples to copy.
- A daemon with a machine file of its own, `--config FILE`, does not read the saved database choice. Name the database in that file under `[store]`, and give `--config FILE` to `temet-workd migrate` and `temet-work check` too. [The database](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#the-database) has the order in which the daemon looks for it.
- If you set `XDG_CONFIG_HOME`, use that folder in place of `~/.config` on this page.

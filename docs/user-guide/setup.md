# Set it up

Do [Install](install.md) first. Then follow these steps in order, as a person or as your own coding agent. Each has the command and how to tell it worked. Stop at the first step that fails and look it up in [Troubleshooting](troubleshooting.md).

## 1. Start a database and name it

The daemon keeps its state in PostgreSQL 19 and does not start without a database. The machine file names where the database's address is, never the address itself, because the address holds the password.

With Docker, from a checkout of the repository, start one and write its address into a file only you may read:

```sh
scripts/postgres-server temet-work-pg 5432
(umask 077 && printf 'postgres://temet_work:%s@127.0.0.1:5432/temet_work\n' \
  "$(cat ~/.config/temet-work/postgres/temet-work-pg/temet_work)" \
  > ~/.config/temet-work/database)
```

`scripts/postgres-server NAME PORT` starts a container listening on 127.0.0.1 only, with the database `temet_work` and the role `temet_work`. It writes the role's password once, mode 0600, to `~/.config/temet-work/postgres/NAME/temet_work`, and never prints it.

With a database of your own, put its address, `postgres://ROLE:PASSWORD@HOST:PORT/DATABASE`, in a file with the same mode, or in an environment variable.

It worked when `docker ps` lists the container `temet-work-pg` and `ls -l ~/.config/temet-work/database` shows `-rw-------`. The daemon refuses a file that anyone but you can read or change.

## 2. Write the machine file

The machine file, `~/.config/temet-work/config.toml`, says what is true of this machine: the database, the projects and where their checkouts are, the agents that can run and the groups that divide the work. Start it with the database:

```toml
# ~/.config/temet-work/config.toml
[store]
database = "file:/home/me/.config/temet-work/database"
```

`env:NAME` takes the address from the variable `NAME` instead. The next step adds the project, a group and an agent to this file. [The machine file](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#the-machine-file) lists every key.

## 3. Add a project

`temet-work add` takes a project's checkout on this machine, or its repository on the code host:

```sh
temet-work add /home/me/src/watch
```

It reads the code host, whether the project has CI and a setup command from the repository, and asks the rest: how many authors work at once, which group takes the project's issues, which work that group does (`refine`, `author`, `review`, `arbitrate`), and which agent (runtime, model and effort) runs them. Without a terminal, as when a script runs it, it asks nothing and refuses, naming each flag it lacks. [Adding a project](https://github.com/temet-ai/temet-work/blob/main/docs/commands.md#adding-a-project) lists each flag.

It writes two things:

- The project's entry, and a new group and agent when your answers name new ones, in the machine file.
- `.temet-work/config.toml` in the repository, in a pull request titled `Add temet-work's project file`, opened through `gh` or `glab` when the default branch has none. Merge it yourself; the daemon never merges it. Until it merges, the project runs with every key's default.

It worked when the command prints the address of the pull request and that the project was added to the machine file.

Instead of `add`, you can write the project by hand. [Configuring temet-work](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#example-setups) has example setups to copy.

## 4. Check the files

```sh
temet-work check
```

Check the projects, agents and groups listed, then read `Readiness`. The command checks the runner, the GitHub token for GitHub projects, each runtime's local sign-in where supported and the database. Follow any manual verification steps.

On a fresh database, expect `Database: missing FILE` and exit 1. Continue to step 5. For other failures, follow the fixes under `Not true of this machine:` or see [Troubleshooting](troubleshooting.md). If the database is ready and the command exits 0, skip to step 6.

## 5. Make the database's tables

```sh
temet-workd migrate
temet-work check
```

If you chose a machine file with `--config FILE`, pass it to both commands. The migration command applies and names each missing migration. Look for `Database: ready` and exit 0 from `check`. The daemon also applies missing migrations on startup.

## 6. Start the daemon

Once it runs, the group takes every open issue of its projects, in milestone order, and each issue uses at least three agent sessions (a refiner, an author and a reviewer) on your own runtime account. To limit that first, list only the milestones you want on the group with `milestones` ([Your first issue](first-issue.md)), or start it held. Run by hand, `temet-workd --hold` takes nothing until `temet-work resume`. Under systemd the unit's `ExecStart` is `temet-workd`, so the service starts taking issues as soon as you enable it or run `scripts/install-daemon`; list the milestones first, or add `--hold` to `ExecStart` and remove it once you have run `temet-work resume` ([Holding and stopping](holding-and-stopping.md)).

Run it in a terminal to try it:

```sh
temet-workd
```

Stop it with Ctrl-C. The agents it started keep running in their terminals.

For a daemon that starts with your login and starts again when anything asks for it, use systemd. From a checkout, `scripts/install-daemon` builds and installs both programs, applies the migrations, installs the units into `~/.config/systemd/user`, restarts the service and waits up to a minute for `temet-work health` to pass. It exits 1 with the service's last log lines when the daemon is not up and healthy by then. With the units already in place, this turns them on:

```sh
systemctl --user enable --now temet-workd.socket temet-workd.service
```

The socket unit holds the socket, so a request from `temet-work`, the desktop app or an agent starts a daemon that is not running. [Holding and stopping](holding-and-stopping.md) explains how to hold the work and how to stop the service for good. The restart rules are in [Running the daemon](https://github.com/temet-ai/temet-work/blob/main/docs/configuration.md#running-the-daemon).

The first time it starts, the daemon makes `~/.config/temet-work/person-token`, mode 0600. `temet-work` sends it for the commands that only a person may run, when you run them from a terminal.

## 7. See that it works

```sh
temet-work health
temet-work status
```

`health` says whether the daemon answers and exits 1 when it does not, or when a reading is over its budget. It worked when both print without an error. [Watching the work](watching.md) says what `status` shows.

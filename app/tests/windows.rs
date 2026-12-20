//! Two daemons on sockets of their own and a window for each, under GPUI's test support with no
//! screen: what a person sees of each, and which of them hears what the person does.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, Entity, Modifiers, MouseButton, TestAppContext, TestDispatcher,
    VisualTestContext, px,
};
use gpui_component::Root;
use temet_work_app::components::overlays::stack;
use temet_work_app::daemon::{LATE, Place};
use temet_work_app::kept_room::{self, Kept, Sizes};
use temet_work_app::pages::project::{Project, Screen, ViewMode};
use temet_work_app::windows::{self, Ground, KeptRoom};
use temet_work_app::{assets, daemons, sample, theme};
use temet_work_view::follow::{Following, Snapshot};
use temet_work_view::ids::{AgentId, DecisionId, IssueId};
use temet_work_view::version::{Guard, Version};
use temet_work_view::view::StateWord;
use temet_work_view::{Command, Reply, Request, View};

/// The longest the test waits for a socket's thread, far longer than one takes.
const WAIT: Duration = Duration::from_secs(5);

const ISSUE: &str = "ankh-morpork/watch#12";

/// What a daemon answers from: the run it says it is, its board, and what it was asked.
struct Board {
    run: &'static str,
    view: View,
    followers: Vec<UnixStream>,
    /// Each read or action, with the run that heard it.
    heard: Vec<(&'static str, Command)>,
    /// The runs and the kinds of their commands ([`kind`]) whose answers wait.
    waits: Vec<(&'static str, &'static str)>,
}

/// A daemon on a socket of its own.
struct Fake {
    path: PathBuf,
    board: Arc<Mutex<Board>>,
    connections: Arc<AtomicUsize>,
}

fn changed(view: &View) -> String {
    let changes = Snapshot::of(view, 0).heard_by(&Following::default()).puts();
    serde_json::to_string(&Reply::Changed {
        version: 0,
        changes,
    })
    .expect("json")
}

impl Fake {
    fn serve(path: PathBuf, run: &'static str, view: View) -> Self {
        let listener = UnixListener::bind(&path).expect("bind");
        let board = Arc::new(Mutex::new(Board {
            run,
            view,
            followers: Vec::new(),
            heard: Vec::new(),
            waits: Vec::new(),
        }));
        let connections = Arc::new(AtomicUsize::new(0));
        let (held, counted) = (board.clone(), connections.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                counted.fetch_add(1, Ordering::SeqCst);
                let board = held.clone();
                std::thread::spawn(move || answer(stream, &board));
            }
        });
        Self {
            path,
            board,
            connections,
        }
    }

    fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    /// The screens and changes `run` was asked for; what a page reads to fill itself is left out.
    fn heard(&self, run: &str) -> Vec<Command> {
        let board = self.board.lock().expect("the board");
        let of = board.heard.iter().filter(|(by, _)| *by == run);
        of.map(|(_, command)| command.clone()).collect()
    }

    /// Another run takes the socket. The one before still holds its own connections.
    fn replace(&self, run: &'static str, view: View) {
        let mut board = self.board.lock().expect("the board");
        (board.run, board.view) = (run, view);
    }

    /// Sends each follower the board as `view`, and says how many took it.
    fn show(&self, view: View) -> usize {
        let mut board = self.board.lock().expect("the board");
        board.view = view;
        let line = changed(&board.view);
        board
            .followers
            .retain_mut(|stream| writeln!(stream, "{line}").is_ok());
        board.followers.len()
    }

    /// Keeps `run`'s answers to commands of this [`kind`] until [`Fake::let_go`].
    fn keep(&self, run: &'static str, kind: &'static str) {
        let mut board = self.board.lock().expect("the board");
        board.waits.push((run, kind));
    }

    fn let_go(&self, run: &'static str, kind: &'static str) {
        let mut board = self.board.lock().expect("the board");
        board.waits.retain(|wait| *wait != (run, kind));
    }

    /// Another run takes the socket with `view`, and the followers of the last one are let go.
    fn restart(&self, run: &'static str, view: View) {
        self.replace(run, view);
        self.hang_up();
    }

    /// Ends each follower's connection.
    fn hang_up(&self) {
        for stream in self.board.lock().expect("the board").followers.drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    /// Stops the daemon: its socket and its connections go.
    fn stop(&self) {
        std::fs::remove_file(&self.path).expect("the socket");
        self.hang_up();
    }
}

/// The kinds of command the test keeps the answers of.
fn kind(command: &Command) -> &'static str {
    match command {
        Command::Stop { .. } => "stop",
        Command::StartStage { .. } => "start",
        Command::Overturn { .. } => "overturn",
        _ => "",
    }
}

fn answer(stream: UnixStream, held: &Mutex<Board>) {
    let mut writer = stream.try_clone().expect("a stream");
    let run = held.lock().expect("the board").run;
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let reply = if line == r#"{"ask":"run"}"# {
            Reply::Done { text: run.into() }
        } else {
            let Ok(request) = serde_json::from_str::<Request>(&line) else {
                return;
            };
            let mut board = held.lock().expect("the board");
            match request.command {
                Command::WatchSummary => {
                    let _ = writeln!(writer, "{}", changed(&board.view));
                    board.followers.push(writer.try_clone().expect("a stream"));
                    continue;
                }
                command @ (Command::Screen { .. }
                | Command::Stop { .. }
                | Command::StartStage { .. }
                | Command::Overturn { .. }) => {
                    let text = match &command {
                        Command::Screen { agent } => format!("{agent} on {run}"),
                        _ => format!("{} done", kind(&command)),
                    };
                    let wait = (run, kind(&command));
                    board.heard.push((run, command));
                    drop(board);
                    while held.lock().expect("the board").waits.contains(&wait) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Reply::Done { text }
                }
                command => {
                    if command.changes() {
                        board.heard.push((run, command));
                    }
                    continue;
                }
            }
        };
        let line = serde_json::to_string(&reply).expect("json");
        if writeln!(writer, "{line}").is_err() {
            return;
        }
    }
}

/// The sample's world with two agents on one issue, of these names and states.
fn world(agents: [(&str, &str, StateWord, Option<&str>); 2]) -> View {
    let mut view = sample::world();
    let like = view
        .agents
        .iter()
        .find(|a| a.issue.as_deref() == Some(ISSUE))
        .or(view.agents.first())
        .expect("an agent")
        .clone();
    view.agents = agents
        .into_iter()
        .map(|(id, role, state, activity)| {
            let mut agent = like.clone();
            agent.id = AgentId::new(id);
            agent.role = role.into();
            agent.issue = Some(ISSUE.into());
            agent.state = state;
            agent.activity = activity.map(Into::into);
            agent.stopped_by_person = false;
            agent
        })
        .collect();
    view
}

struct App {
    cx: &'static mut TestAppContext,
}

impl App {
    fn new() -> Self {
        let text = Arc::new(gpui_wgpu::CosmicTextSystem::new("Archivo"));
        let cx: &'static mut TestAppContext = Box::leak(Box::new(
            TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text),
        ));
        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_component::init(cx);
            cx.text_system()
                .add_fonts(assets::faces())
                .expect("the faces load");
            theme::apply(cx, "dark").expect("the dark theme");
            cx.set_reduce_motion(true);
        });
        Self { cx }
    }

    /// The app with the window of `usual` open, its list of daemons kept at `file`.
    fn started(file: PathBuf, usual: &Fake) -> Self {
        Self::started_in(file, usual, KeptRoom::default())
    }

    /// The same, with the place and sizes `room` keeps.
    fn started_in(file: PathBuf, usual: &Fake, room: KeptRoom) -> Self {
        let mut app = Self::new();
        let ground = Ground {
            file: Some(file),
            usual: usual.path.clone(),
            started: usual.path.clone(),
            place: Rc::new(|_| Place::Custom),
            room,
        };
        app.cx
            .update(|cx| windows::start(ground, None, cx))
            .expect("a window");
        app.until("the first board", |app| !app.agents("Default").is_empty());
        app
    }

    /// The window that names its daemon `name`.
    fn window(&mut self, name: &str) -> Option<(AnyWindowHandle, Entity<Project>)> {
        self.cx.windows().into_iter().find_map(|window| {
            let root = window.downcast::<Root>()?;
            let page = root
                .update(self.cx, |root, _, _| root.view().clone())
                .ok()?
                .downcast::<Project>()
                .ok()?;
            let called = page.read_with(self.cx, |p, _| p.daemon_name().cloned());
            (called.as_deref() == Some(name)).then_some((window, page))
        })
    }

    fn page(&mut self, name: &str) -> Entity<Project> {
        self.window(name).expect("a window").1
    }

    /// `act` on the window that names its daemon `name`, made active and drawn.
    fn on<T>(&mut self, name: &str, act: impl FnOnce(&mut VisualTestContext) -> T) -> T {
        let (window, _) = self.window(name).expect("a window");
        let mut vcx = VisualTestContext::from_window(window, self.cx);
        vcx.update(|window, _| window.activate_window());
        draw(&mut vcx);
        act(&mut vcx)
    }

    fn click(&mut self, name: &str, selector: &'static str) {
        self.on(name, |vcx| click(vcx, selector));
    }

    /// Runs what is ready until `done`, for at most [`WAIT`] of real time.
    #[track_caller]
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let end = Instant::now() + WAIT;
        loop {
            self.cx.run_until_parked();
            if done(self) {
                return;
            }
            assert!(Instant::now() < end, "not done within {WAIT:?}: {what}");
            std::thread::park_timeout(Duration::from_millis(2));
        }
    }

    fn pass(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
    }

    /// The agents the window named `name` lists, each with its state's status.
    fn agents(&mut self, name: &str) -> Vec<(String, String)> {
        self.page(name).read_with(self.cx, |p, _| {
            p.view()
                .all
                .machines
                .iter()
                .flat_map(|m| &m.agents)
                .map(|a| (a.id.to_string(), a.status.name().to_string()))
                .collect()
        })
    }

    /// Whether the window named `name` draws `selector`.
    fn drawn(&mut self, name: &str, selector: &'static str) -> bool {
        self.on(name, |vcx| vcx.debug_bounds(selector).is_some())
    }

    fn toast(&mut self, name: &str) -> Option<String> {
        self.page(name)
            .read_with(self.cx, |p, _| p.toast().map(ToString::to_string))
    }

    fn screen(&mut self, name: &str) -> Option<String> {
        self.page(name)
            .read_with(self.cx, |p, _| p.agent_pane().map(|a| a.screen.to_string()))
    }
}

fn draw(vcx: &mut VisualTestContext) {
    vcx.run_until_parked();
    vcx.update(|window, cx| window.draw(cx).clear(cx));
}

#[track_caller]
fn click(vcx: &mut VisualTestContext, selector: &'static str) {
    let bounds = vcx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("nothing drawn as {selector}"));
    vcx.simulate_click(bounds.center(), Modifiers::none());
    draw(vcx);
}

fn pair(a: (&str, &str), b: (&str, &str)) -> Vec<(String, String)> {
    [a, b].map(|(id, s)| (id.into(), s.into())).into()
}

#[test]
fn each_window_shows_and_reaches_only_the_run_it_drew() {
    use StateWord::{Blocked, Working};
    let folder = tempfile::Builder::new()
        .prefix("tw-win-")
        .tempdir()
        .expect("a folder");
    let at = |name: &str| folder.path().join(name);
    let main = Fake::serve(
        at("main.sock"),
        "patrol",
        world([
            ("author-1", "author", Working, None),
            ("reviewer-1", "reviewer", Working, None),
        ]),
    );
    let asks = Some("needs permission to read the rota");
    let readers = world([
        ("reader-1", "reader", Blocked, asks),
        ("author-1", "author", Working, None),
    ]);
    let second = Fake::serve(at("readers.sock"), "lamps", readers.clone());
    let mut app = App::started(at("app-daemons.json"), &main);

    app.click("Default", "daemon-name");
    let socket = second.path.display().to_string();
    app.on("Default", |vcx| {
        click(vcx, "daemons-name");
        vcx.simulate_input("Readers");
        click(vcx, "daemons-socket");
        vcx.simulate_input(&socket);
        click(vcx, "daemons-add");
        assert!(vcx.debug_bounds("daemon-row-Readers").is_some());
        assert!(vcx.debug_bounds("daemon-open-Default").is_none());
    });
    assert_eq!(second.connections(), 0, "a listed daemon is not asked");

    app.click("Default", "daemon-open-Readers");
    app.until("the second board", |app| {
        app.window("Readers").is_some() && !app.agents("Readers").is_empty()
    });
    assert_eq!(app.cx.windows().len(), 2);
    let screen = app
        .page("Readers")
        .read_with(app.cx, |p, _| p.screen().clone());
    assert_eq!(screen, Screen::Agents);
    let running = pair(("reader-1", "blocked"), ("author-1", "running"));
    assert_eq!(app.agents("Readers"), running);
    let of_main = pair(("author-1", "running"), ("reviewer-1", "running"));
    assert_eq!(app.agents("Default"), of_main, "each has its own agents");

    app.click("Readers", "agent-row-reader-1");
    app.until("the reader's screen", |app| {
        app.screen("Readers").as_deref() == Some("reader-1 on lamps")
    });
    app.click("Readers", "agent-stop");
    let stop = Command::Stop {
        agent: AgentId::new("reader-1"),
    };
    app.until("the stop", |_| second.heard("lamps").contains(&stop));
    app.until("the stop taken", |app| !app.drawn("Readers", "agent-stop"));
    let asked = second.heard("lamps").len();
    for _ in 0..15 {
        app.pass(Duration::from_secs(1));
    }
    assert!(app.drawn("Readers", "terminal-screen"));
    assert_eq!(
        second.heard("lamps").len(),
        asked,
        "a stopped session is read no more, though the board is as it was"
    );
    assert!(main.heard("patrol").is_empty(), "the other heard nothing");
    let watched = second.connections();

    let alias = at("alias");
    std::os::unix::fs::symlink(folder.path(), &alias).expect("a link");
    let listed = at("app-daemons.json");
    let typed = std::fs::read_to_string(&listed).expect("the list");
    assert!(typed.contains(&socket), "kept as typed: {typed}");
    let linked = alias.join("readers.sock").display().to_string();
    std::fs::write(&listed, typed.replace(&socket, &linked)).expect("write");
    app.click("Default", "daemon-name");
    app.click("Default", "daemon-open-Readers");
    app.cx.run_until_parked();
    let windows = app.cx.windows().len();
    assert_eq!(windows, 2, "another path to it goes to the window there is");
    assert_eq!(second.connections(), watched);

    app.page("Default").update(app.cx, |p, cx| {
        p.show_agents();
        p.changed(cx);
    });
    app.click("Default", "agent-row-author-1");
    app.until("the author's screen", |app| {
        app.screen("Default").as_deref() == Some("author-1 on patrol")
    });
    main.stop();
    app.until("the first run lost", |app| {
        app.pass(Duration::from_secs(1));
        let states = app.agents("Default");
        states == pair(("author-1", "unknown"), ("reviewer-1", "unknown"))
    });
    assert!(!app.drawn("Default", "agent-stop"), "nothing to stop it");
    assert!(app.drawn("Default", "terminal-screen"), "what was read");
    let view = main.board.lock().expect("the board").view.clone();
    let again = Fake::serve(main.path.clone(), "patrol", view);
    app.until("the same run's session", |app| {
        app.pass(Duration::from_secs(1));
        !again.heard("patrol").is_empty()
    });
    app.until("its controls", |app| app.drawn("Default", "agent-stop"));
    assert_eq!(second.show(readers.clone()), 1, "the second goes on");
    assert_eq!(app.agents("Readers")[1], running[1]);

    assert!(app.screen("Readers").is_some(), "the session stays open");
    second.replace("bells", readers.clone());
    app.click("Readers", "agent-row-author-1");
    app.until("the new run's board", |app| app.screen("Readers").is_none());
    assert_eq!(app.agents("Readers"), running);
    assert!(
        second.heard("bells").is_empty(),
        "a click on the last run's board reaches no agent of the new one"
    );
    app.click("Readers", "agent-row-author-1");
    app.until("the new run's screen", |app| {
        app.screen("Readers").as_deref() == Some("author-1 on bells")
    });
    let screens: BTreeSet<String> = second
        .heard("bells")
        .iter()
        .map(|command| format!("{command:?}"))
        .collect();
    assert_eq!(screens.len(), 1, "{screens:?}");
    second.keep("bells", "stop");
    app.click("Readers", "agent-stop");
    let late = Command::Stop {
        agent: AgentId::new("author-1"),
    };
    app.until("the stop on its way", |_| {
        second.heard("bells").contains(&late)
    });
    second.restart("clocks", readers.clone());
    let mut tries = 0;
    app.until("the third run's board", |app| {
        if tries < 3 {
            app.pass(Duration::from_secs(1));
            tries += 1;
        }
        app.screen("Readers").is_none()
    });
    second.let_go("bells", "stop");
    app.until("the late answer", |app| {
        app.toast("Readers").as_deref() == Some(LATE)
    });
    assert_eq!(app.agents("Readers"), running, "no agent is marked stopped");
    assert!(second.heard("clocks").is_empty());

    let (window, page) = app.window("Readers").expect("a window");
    let gone = page.downgrade();
    drop(page);
    window
        .update(app.cx, |_, window, _| window.remove_window())
        .expect("closed");
    app.until("the page let go", |_| gone.upgrade().is_none());
    let before = second.connections();
    app.until("its connection ended", |_| {
        second.show(readers.clone()) == 0
    });
    app.pass(Duration::from_secs(90));
    assert_eq!(second.connections(), before, "no window, no connection");

    let old = Fake::serve(at("old.sock"), "", readers);
    let socket = old.path.to_str().expect("a path");
    daemons::add(&listed, "Old", socket, &[]).expect("listed");
    app.click("Default", "daemon-name");
    app.click("Default", "daemon-open-Old");
    app.until("the old daemon's board", |app| {
        app.window("Old").is_some() && !app.agents("Old").is_empty()
    });
    app.click("Old", "agent-row-reader-1");
    assert!(app.drawn("Old", "agent-pane"));
    for control in ["agent-stop", "terminal-screen"] {
        assert!(
            !app.drawn("Old", control),
            "{control} on a board only shown"
        );
    }
    let pane = app.page("Old").read_with(app.cx, |p, _| p.agent_pane());
    let why = pane.and_then(|pane| pane.problem).expect("why");
    assert!(why.contains("too old to say which run"), "{why}");
    let asked = old.connections();
    app.pass(Duration::from_secs(5));
    assert_eq!(old.connections(), asked, "its board's connection alone");
}

#[test]
fn what_a_person_cleared_or_opened_of_one_run_is_let_go_when_another_answers() {
    use StateWord::{Blocked, Idle, Working};
    const CLEARED: &str = "tracker";
    const OF_ISSUE: &str = "summary ankh-morpork/guild#3";
    const ROW: &str = "issue-ankh-morpork/guild#3";
    let folder = tempfile::Builder::new()
        .prefix("tw-run-")
        .tempdir()
        .expect("a folder");
    let board = |author, issue: &str| {
        let mut view = world([
            ("reader-1", "reader", Blocked, None),
            ("author-1", "author", author, None),
        ]);
        for agent in &mut view.agents {
            agent.issue = Some(issue.into());
        }
        for name in [CLEARED, OF_ISSUE] {
            view.problems.insert(name.into(), "no answer".into());
        }
        view
    };
    let fake = Fake::serve(
        folder.path().join("main.sock"),
        "patrol",
        board(Working, ISSUE),
    );
    let mut app = App::started(folder.path().join("app-daemons.json"), &fake);
    let listed = |app: &mut App| {
        app.page("Default").read_with(app.cx, |p, _| {
            let all = p.problems().chain(p.cleared_problems());
            let reports: Vec<u64> = all.map(|problem| problem.report).collect();
            (p.problems().count(), p.cleared_problems().count(), reports)
        })
    };
    let on_board = |app: &mut App, author: &str| {
        app.until("the next board", |app| {
            app.pass(Duration::from_secs(1));
            app.agents("Default")[1].1 == author
        });
    };
    let draft = |app: &mut App| {
        app.page("Default").read_with(app.cx, |p, _| {
            p.refining().map(|r| (r.key.clone(), r.not_done.is_some()))
        })
    };

    app.click("Default", "problems-count");
    app.click("Default", "clear-tracker");
    let first = listed(&mut app);
    assert_eq!((first.0, first.1), (1, 1));
    fake.restart("patrol", board(Idle, ISSUE));
    on_board(&mut app, "idle");
    assert_eq!(listed(&mut app), first, "one run, so it stays cleared");

    app.click("Default", "problem-summary ankh-morpork/guild#3");
    let shown = |app: &mut App| {
        app.page("Default").read_with(app.cx, |p, _| {
            (p.view().project.to_string(), p.selected().cloned())
        })
    };
    let waits = ("ankh-morpork/guild".to_string(), None);
    assert_eq!(shown(&mut app), waits, "its issue has not arrived");
    fake.restart("lamps", board(Working, "ankh-morpork/guild#3"));
    on_board(&mut app, "running");
    assert!(app.on("Default", |vcx| vcx.debug_bounds(ROW).is_some()));
    assert_eq!(
        shown(&mut app),
        waits,
        "the new run's issue opens for no old press"
    );
    let second = listed(&mut app);
    assert_eq!((second.0, second.1), (2, 0), "the same key is a new report");
    assert!(second.2.iter().all(|report| !first.2.contains(report)));
    app.page("Default").update(app.cx, |p, _| {
        p.clear_problems(&first.2);
        p.open_problem(first.2[0], None);
        assert!(p.problem_details().is_none(), "a press on an old row");
    });
    assert_eq!(listed(&mut app), second);

    app.click("Default", "problems-count");
    app.click("Default", "details-tracker");
    assert!(app.on("Default", |vcx| {
        vcx.debug_bounds("problem-diagnostic").is_some()
    }));
    fake.restart("bells", board(Idle, ISSUE));
    on_board(&mut app, "idle");
    assert!(app.on("Default", |vcx| {
        vcx.debug_bounds("problem-diagnostic").is_none()
    }));

    app.page("Default").update(app.cx, |p, cx| {
        p.show_agents();
        p.changed(cx);
    });
    app.click("Default", "agent-row-author-1");
    app.until("the author's screen", |app| {
        app.screen("Default").as_deref() == Some("author-1 on bells")
    });
    app.click("Default", "agent-close");
    let reopens =
        |app: &mut App| app.on("Default", |vcx| vcx.debug_bounds("pane-reopen").is_some());
    assert!(reopens(&mut app));
    let asked = fake.heard("bells").len();
    fake.restart("clocks", board(Working, ISSUE));
    on_board(&mut app, "running");
    assert!(!reopens(&mut app), "the new run's agent is another");

    app.page("Default").update(app.cx, |p, cx| {
        p.choose_project(&"ankh-morpork/watch".into());
        p.set_mode(ViewMode::Board);
        p.changed(cx);
    });
    let menu = |app: &mut App| app.on("Default", |vcx| vcx.update(|w, cx| stack::covered(w, cx)));
    app.click("Default", "card-ankh-morpork/watch#12-actions");
    assert!(menu(&mut app));
    fake.restart("chimes", board(Idle, ISSUE));
    on_board(&mut app, "idle");
    assert!(!menu(&mut app), "a menu of the last run's card");

    let drags = |app: &mut App| app.on("Default", |vcx| vcx.update(|_, cx| cx.has_active_drag()));
    app.on("Default", |vcx| {
        let card = vcx
            .debug_bounds("card-ankh-morpork/watch#12")
            .expect("a card");
        let (from, none) = (card.center(), Modifiers::none());
        vcx.simulate_mouse_down(from, MouseButton::Left, none);
        let to = from + gpui::point(gpui::px(8.), gpui::px(8.));
        vcx.simulate_mouse_move(to, MouseButton::Left, none);
    });
    assert!(drags(&mut app), "a card on its way to another stage");
    fake.restart("gongs", board(Working, ISSUE));
    on_board(&mut app, "running");
    assert!(!drags(&mut app), "it lands in no stage of the new run");

    let needs = |author, version| {
        let mut view = board(author, ISSUE);
        for issue in &mut view.issues {
            issue.version = version;
        }
        view
    };
    const START: &str = "work-ankh-morpork/watch#18-act";
    const CONFIRM: &str = "overturn-4-confirm";
    let reason_drawn = |app: &mut App| {
        app.on("Default", |vcx| {
            vcx.debug_bounds("overturn-4-reason").is_some()
        })
    };
    let overturn = |app: &mut App, reason: &str| {
        app.on("Default", |vcx| {
            click(vcx, "overturn-4");
            click(vcx, "overturn-4-reason");
            vcx.simulate_input(reason);
            draw(vcx);
        });
    };
    let start_of = |version| Command::StartStage {
        issue: IssueId::new("ankh-morpork/watch", "18"),
        stage: "plan".into(),
        guard: Guard {
            expect: Some(Version::Revision(version)),
            force: false,
        },
    };
    let overturn_for = |reason: &str| Command::Overturn {
        decision: DecisionId(4),
        option: 2,
        reason: reason.into(),
    };
    app.page("Default").update(app.cx, |p, cx| {
        p.show_projects(None);
        p.changed(cx);
    });
    app.on("Default", |vcx| {
        vcx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(1600.)));
    });
    fake.restart("tocsins", needs(Idle, 7));
    on_board(&mut app, "idle");
    for kind in ["start", "overturn"] {
        fake.keep("tocsins", kind);
        fake.keep("knells", kind);
    }
    overturn(&mut app, "The bridge floods");
    fake.restart("tocsins", needs(Working, 7));
    on_board(&mut app, "running");
    assert!(reason_drawn(&mut app), "one run, so what was typed stays");
    app.click("Default", START);
    app.until("the start on its way", |_| fake.heard("tocsins").len() == 1);
    app.click("Default", CONFIRM);
    let of_old = [start_of(7), overturn_for("The bridge floods")];
    app.until("both on their way", |_| fake.heard("tocsins") == of_old);

    fake.restart("knells", needs(Idle, 8));
    app.until("the new run's board", |app| {
        app.pass(Duration::from_millis(100));
        app.agents("Default")[1].1 == "idle"
    });
    assert!(
        !reason_drawn(&mut app),
        "decision 4 of the new run is another"
    );
    let told = app.toast("Default").expect("a toast");
    let cleared = "1 reason you typed to overturn a decision was cleared.";
    assert!(told.ends_with(cleared), "{told}");
    assert!(
        !app.page("Default").read_with(app.cx, |p, _| p.unsent()),
        "nothing typed is left to send"
    );
    app.click("Default", START);
    app.until("the new start on its way", |_| {
        fake.heard("knells").len() == 1
    });
    overturn(&mut app, "The lamps are out");
    app.click("Default", CONFIRM);
    let of_new = [start_of(8), overturn_for("The lamps are out")];
    app.until("both sent to the new run", |_| {
        fake.heard("knells") == of_new
    });
    for kind in ["start", "overturn"] {
        app.page("Default").update(app.cx, |p, _| p.dismiss_toast());
        fake.let_go("tocsins", kind);
        app.until("the last run's answer", |app| {
            app.toast("Default").as_deref() == Some(LATE)
        });
        app.click("Default", START);
        app.click("Default", CONFIRM);
        app.cx.run_until_parked();
        assert_eq!(
            fake.heard("knells"),
            of_new,
            "{kind}: what the new run was asked is still on its way"
        );
        assert!(reason_drawn(&mut app), "{kind}");
    }
    for kind in ["start", "overturn"] {
        fake.let_go("knells", kind);
        let done = format!("{kind} done");
        app.until("the new run's answer", |app| {
            app.toast("Default").as_deref() == Some(done.as_str())
        });
    }
    assert!(!app.page("Default").read_with(app.cx, |p, _| p.unsent()));
    assert_eq!(fake.heard("tocsins"), of_old);
    assert_eq!(fake.heard("knells"), of_new);

    fake.replace("rolls", needs(Working, 9));
    app.click("Default", START);
    on_board(&mut app, "running");
    assert!(
        fake.heard("rolls").is_empty(),
        "a start pressed on the last run's board"
    );
    assert!(
        !reason_drawn(&mut app),
        "a confirm whose overturn was done is let go too"
    );

    app.page("Default").update(app.cx, |p, cx| {
        p.choose_project(&"ankh-morpork/watch".into());
        p.open_refine(&ISSUE.into());
        p.changed(cx);
    });
    assert_eq!(draft(&mut app), Some((ISSUE.into(), false)));
    fake.restart("rattles", board(Idle, ISSUE));
    on_board(&mut app, "idle");
    assert_eq!(
        draft(&mut app),
        Some((ISSUE.into(), true)),
        "kept to be sent by hand"
    );
    assert_eq!(fake.heard("bells").len(), asked);
    for run in ["patrol", "lamps", "clocks", "chimes", "gongs", "rattles"] {
        assert!(
            fake.heard(run).is_empty(),
            "{run} heard only its board's reads"
        );
    }
}

#[test]
fn the_first_window_opens_as_it_was_left_and_a_drag_is_one_write() {
    use StateWord::Working;
    let folder = tempfile::Builder::new()
        .prefix("tw-win-")
        .tempdir()
        .expect("a folder");
    let fake = Fake::serve(
        folder.path().join("main.sock"),
        "patrol",
        world([
            ("author-1", "author", Working, None),
            ("reviewer-1", "reviewer", Working, None),
        ]),
    );
    let sizes = Sizes {
        nav: Some(320.),
        pane: Some(500.),
        ..Sizes::default()
    };
    let place = kept_room::Place {
        display: None,
        x: 0.,
        y: 0.,
        width: 1300.,
        height: 820.,
        fills: kept_room::Fills::Window,
    };
    let written = Rc::new(RefCell::new(Vec::<Kept>::new()));
    let writes = written.clone();
    let room = KeptRoom {
        kept: Kept {
            place: Some(place),
            sizes,
        },
        write: Some(Rc::new(move |kept| writes.borrow_mut().push(kept.clone()))),
    };
    let mut app = App::started_in(folder.path().join("app-daemons.json"), &fake, room);
    let size = app.on("Default", |vcx| vcx.update(|w, _| w.viewport_size()));
    assert_eq!(size, gpui::size(px(1300.), px(820.)));
    let page = app.page("Default");
    assert_eq!(page.read_with(app.cx, |p, _| p.sizes()), sizes);
    app.pass(Duration::from_secs(5));
    let placed = written.borrow_mut().split_off(0);
    assert_eq!(placed.len(), 1, "the screen it was on is gone");
    let place = placed[0].place.clone().expect("a place");
    assert!(place.display.is_some());
    assert_eq!((place.width, place.height), (1300., 820.));
    app.pass(Duration::from_secs(5));
    assert_eq!(written.borrow().len(), 0, "nothing was changed");

    for width in 330..350 {
        page.update(app.cx, |p, cx| {
            p.set_nav_width(px(width as f32));
            cx.notify();
        });
        app.pass(Duration::from_millis(10));
    }
    app.pass(Duration::from_secs(5));
    let kept = written.borrow().clone();
    assert_eq!(kept.len(), 1, "one drag");
    assert_eq!(kept[0].sizes.nav, Some(349.));
}

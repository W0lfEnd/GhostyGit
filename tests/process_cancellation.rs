use rustgit_client::{
    cancellation::Cancellation,
    git::Repository,
    worker::{Event, Kind, Request, Response, Worker},
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn main() {
    let mut args = std::env::args_os().skip(1);
    match args.next().as_deref().and_then(|arg| arg.to_str()) {
        Some("--stall") => {
            stall(&PathBuf::from(args.next().unwrap()));
            return;
        }
        Some("--descendant") => {
            descendant(&PathBuf::from(args.next().unwrap()));
            return;
        }
        _ => {}
    }
    cancelled_scope_starts_no_git_and_restores_the_previous_scope();
    superseding_read_stops_the_command_tree_and_runs_the_next_read();
    cancellation_works_when_the_queue_is_full();
    dropping_worker_stops_its_active_read();
    progress_cancel_stops_its_read_without_a_new_epoch();
    superseding_epochs_do_not_abort_an_active_commit();
    println!("6 process cancellation scenarios passed");
}

fn configure_helper(command: &mut Command) {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
}

fn descendant(directory: &Path) {
    fs::write(directory.join("child.pid"), std::process::id().to_string()).unwrap();
    let mut counter = 0_u64;
    while !directory.join("stop").exists() {
        fs::write(directory.join("heartbeat"), counter.to_string()).unwrap();
        counter += 1;
        thread::sleep(Duration::from_millis(20));
    }
}

fn stall(directory: &Path) {
    eprint!("remote: Counting objects: 5000\rremote: Receiving objects: 50%\r");
    fs::write(directory.join("parent.pid"), std::process::id().to_string()).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.arg("--descendant").arg(directory);
    configure_helper(&mut command);
    let mut child = command.spawn().unwrap();
    while !directory.join("stop").exists() {
        thread::sleep(Duration::from_millis(20));
    }
    child.wait().unwrap();
}

struct Fixture {
    root: PathBuf,
    done: Arc<AtomicBool>,
}
impl Fixture {
    fn new() -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("rustgit-cancel-{}-{unique}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("stall")).unwrap();
        let fixture = Self {
            root,
            done: Arc::new(AtomicBool::new(false)),
        };
        fixture.git(&["init", "--initial-branch=main"]);
        for (key, value) in [
            ("user.name", "Cancellation Test"),
            ("user.email", "cancel@example.invalid"),
            ("commit.gpgsign", "false"),
            ("protocol.ext.allow", "always"),
            ("core.hooksPath", ".git/hooks"),
            ("core.fsmonitor", "false"),
        ] {
            fixture.git(&["config", key, value]);
        }
        fs::write(fixture.root.join("tracked.txt"), "base\n").unwrap();
        fixture.git(&["add", "."]);
        fixture.git(&["commit", "-m", "Base"]);
        fixture.git(&["init", "--bare", "remote.git"]);
        // A broken cancellation must fail the test rather than leave helpers behind.
        let done = fixture.done.clone();
        let stop = fixture.root.join("stall/stop");
        thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(12);
            while !done.load(Ordering::Acquire) {
                if Instant::now() >= deadline {
                    let _ = fs::write(stop, "watchdog");
                    return;
                }
                thread::sleep(Duration::from_millis(20));
            }
        });
        fixture
    }
    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(&self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "")
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().into()
    }
    fn repo(&self) -> Repository {
        Repository::open(&self.root).unwrap()
    }
    fn slow_url(&self) -> String {
        let escape = |path: &Path| {
            path.to_string_lossy()
                .replace('\\', "/")
                .replace('%', "%%")
                .replace(' ', "% ")
        };
        format!(
            "ext::{} --stall {}",
            escape(&std::env::current_exe().unwrap()),
            escape(&self.root.join("stall"))
        )
    }
    fn ready(&self) -> [u32; 2] {
        let directory = self.root.join("stall");
        let start = Instant::now();
        loop {
            if let (Ok(parent), Ok(child)) = (
                fs::read_to_string(directory.join("parent.pid")),
                fs::read_to_string(directory.join("child.pid")),
            ) && let (Ok(parent), Ok(child)) = (parent.parse(), child.parse())
            {
                return [parent, child];
            }
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "The local helper did not start."
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Release);
        let _ = fs::write(self.root.join("stall/stop"), "cleanup");
        if self.root.parent() == Some(std::env::temp_dir().as_path())
            && self
                .root
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("rustgit-cancel-")
        {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

fn next_event(receiver: &async_channel::Receiver<Event>) -> Event {
    let start = Instant::now();
    loop {
        if let Ok(event) = receiver.try_recv() {
            return event;
        }
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "The worker did not finish the cancelled read."
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(windows)]
fn alive(pid: u32) -> bool {
    use windows::Win32::{
        Foundation::{CloseHandle, WAIT_TIMEOUT},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    // The IDs come only from the helpers created by this test.
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return false;
        };
        let running = WaitForSingleObject(handle, 0) == WAIT_TIMEOUT;
        CloseHandle(handle).unwrap();
        running
    }
}

#[cfg(unix)]
fn alive(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    if let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat"))
        && stat
            .rsplit_once(')')
            .is_some_and(|(_, tail)| tail.trim_start().starts_with('Z'))
    {
        return false;
    }
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    unsafe { kill(pid as i32, 0) == 0 }
}

fn require_stopped(pids: [u32; 2]) {
    let start = Instant::now();
    while pids.into_iter().any(alive) {
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "A cancelled helper remained alive: {pids:?}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn cancelled_scope_starts_no_git_and_restores_the_previous_scope() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    let cancellation = Cancellation::new();
    cancellation.cancel();
    let result = cancellation.run(|| repo.check_remote_url(&fixture.slow_url()));
    assert!(result.unwrap_err().0.contains("cancelled"));
    assert!(!fixture.root.join("stall/parent.pid").exists());
    assert!(repo.changes().is_ok());
    println!("passed: a cancelled scope starts no command and does not leak to later reads");
}

fn superseding_read_stops_the_command_tree_and_runs_the_next_read() {
    let fixture = Fixture::new();
    let independent_directory = fixture.root.join("independent");
    fs::create_dir(&independent_directory).unwrap();
    let mut independent_command = Command::new(std::env::current_exe().unwrap());
    independent_command
        .arg("--descendant")
        .arg(&independent_directory);
    configure_helper(&mut independent_command);
    let independent = Independent {
        child: independent_command.spawn().unwrap(),
        directory: independent_directory,
    };
    let repo = fixture.repo();
    let (worker, receiver) = Worker::new();
    assert!(worker.submit(
        1,
        Some(repo.clone()),
        Request::CheckRemote {
            url: fixture.slow_url()
        }
    ));
    let pids = fixture.ready();
    let start = Instant::now();
    assert!(worker.submit(
        2,
        Some(repo),
        Request::CheckRemote {
            url: fixture.root.join("remote.git").to_string_lossy().into()
        }
    ));
    let first = next_event(&receiver);
    assert_eq!(first.epoch, 1);
    assert!(first.result.is_err());
    let next = next_event(&receiver);
    assert_eq!(next.epoch, 2);
    assert!(matches!(next.result, Ok(Response::RemoteChecked)));
    assert!(start.elapsed() < Duration::from_secs(2));
    require_stopped(pids);
    assert!(
        alive(independent.child.id()),
        "Cancelling Git stopped an unrelated helper."
    );
    println!("passed: a superseding read stops the process tree and the next Git read completes");
}

struct Independent {
    child: std::process::Child,
    directory: PathBuf,
}
impl Drop for Independent {
    fn drop(&mut self) {
        let _ = fs::write(self.directory.join("stop"), "cleanup");
        let start = Instant::now();
        while self.child.try_wait().ok().flatten().is_none() {
            if start.elapsed() > Duration::from_secs(1) {
                let _ = self.child.kill();
                let _ = self.child.wait();
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn cancellation_works_when_the_queue_is_full() {
    let fixture = Fixture::new();
    let repo = fixture.repo();
    let (worker, receiver) = Worker::new();
    assert!(worker.submit(
        1,
        Some(repo.clone()),
        Request::CheckRemote {
            url: fixture.slow_url()
        }
    ));
    let pids = fixture.ready();
    for epoch in 2..=9 {
        assert!(worker.submit(epoch, Some(repo.clone()), Request::Status));
    }
    assert!(!worker.submit(10, Some(repo.clone()), Request::Status));
    assert!(worker.submit(11, Some(repo), Request::CancelRemote));
    let event = next_event(&receiver);
    assert_eq!(event.kind, Kind::Remote);
    assert!(event.result.is_err());
    let event = next_event(&receiver);
    assert_eq!(event.epoch, 9);
    assert!(matches!(event.result, Ok(Response::Status(..))));
    require_stopped(pids);
    println!("passed: URL cancellation bypasses a full work queue");
}

fn dropping_worker_stops_its_active_read() {
    let fixture = Fixture::new();
    let (worker, receiver) = Worker::new();
    assert!(worker.submit(
        1,
        Some(fixture.repo()),
        Request::CheckRemote {
            url: fixture.slow_url()
        }
    ));
    let pids = fixture.ready();
    drop(worker);
    assert!(next_event(&receiver).result.is_err());
    require_stopped(pids);
    println!("passed: closing the worker stops its active read");
}

fn superseding_epochs_do_not_abort_an_active_commit() {
    let fixture = Fixture::new();
    fs::write(fixture.root.join("tracked.txt"), "committed\n").unwrap();
    let quote = |path: &Path| {
        format!(
            "'{}'",
            path.to_string_lossy()
                .replace('\\', "/")
                .replace('\'', "'\\''")
        )
    };
    let hook = fixture.root.join(".git/hooks/pre-commit");
    fs::write(
        &hook,
        format!(
            "#!/bin/sh\nexec {} --stall {}\n",
            quote(&std::env::current_exe().unwrap()),
            quote(&fixture.root.join("stall"))
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let repo = fixture.repo();
    let (worker, receiver) = Worker::new();
    assert!(worker.submit(
        1,
        Some(repo.clone()),
        Request::Commit {
            paths: vec!["tracked.txt".into()],
            message: "A serialized commit".into(),
            amend: false,
            push: false,
            confirmed_exclusions: None,
        }
    ));
    let pids = fixture.ready();
    let progress = worker.progress_listener();
    let current = progress.snapshot().expect("active commit progress");
    assert!(!current.cancellable);
    assert!(!progress.cancel(current.id));
    assert!(worker.submit(2, Some(repo), Request::Refresh));
    thread::sleep(Duration::from_millis(100));
    assert!(
        pids.into_iter().all(alive),
        "A read epoch interrupted a commit."
    );
    fs::write(fixture.root.join("stall/stop"), "release the hook").unwrap();
    assert!(matches!(
        next_event(&receiver).result,
        Ok(Response::Mutation {
            committed: true,
            ..
        })
    ));
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%s"]),
        "A serialized commit"
    );
    assert_eq!(fixture.git(&["show", "HEAD:tracked.txt"]), "committed");
    println!("passed: an active commit completes after read epochs change");
}

fn progress_cancel_stops_its_read_without_a_new_epoch() {
    let fixture = Fixture::new();
    let (worker, receiver) = Worker::new();
    let progress = worker.progress_listener();
    assert!(worker.submit(
        1,
        Some(fixture.repo()),
        Request::CheckRemote {
            url: fixture.slow_url()
        }
    ));
    let pids = fixture.ready();
    let start = Instant::now();
    let snapshot = loop {
        if let Some(snapshot) = progress.snapshot()
            && snapshot.fraction.is_some()
        {
            break snapshot;
        }
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "The stderr progress did not arrive."
        );
        thread::sleep(Duration::from_millis(10));
    };
    assert!((snapshot.fraction.unwrap() - 0.55).abs() < 0.000001);
    assert!(snapshot.cancellable);
    assert!(progress.cancel(snapshot.id));
    let event = next_event(&receiver);
    assert_eq!(event.epoch, 1);
    assert!(matches!(event.result, Ok(Response::Cancelled)));
    require_stopped(pids);
    assert!(progress.snapshot().is_none());
    assert!(worker.submit(2, Some(fixture.repo()), Request::Status));
    assert!(matches!(
        next_event(&receiver).result,
        Ok(Response::Status(..))
    ));
    println!("passed: progress cancellation stops its process tree without a newer request");
}

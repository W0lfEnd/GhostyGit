//! Current task state and Rebased's GitStandardProgressAnalyzer.
use crate::cancellation::Cancellation;
use std::{
    cell::RefCell,
    io::Read,
    sync::{Arc, Mutex},
    time::Instant,
};

const LINE_LIMIT: usize = 4096;

thread_local! { static CURRENT: RefCell<Option<Reporter>> = const {RefCell::new(None)}; }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presentation {
    Background,
    Modal,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub id: u64,
    pub title: Arc<str>,
    pub text: Arc<str>,
    pub details: Arc<str>,
    pub fraction: Option<f32>,
    pub started: Instant,
    pub presentation: Presentation,
    pub cancellable: bool,
    pub stopping: bool,
}

struct Active {
    snapshot: Snapshot,
    cancellation: Option<Cancellation>,
}
type State = Arc<Mutex<Option<Active>>>;

#[derive(Clone)]
pub struct Hub {
    state: State,
    tx: async_channel::Sender<()>,
    rx: async_channel::Receiver<()>,
}

pub struct Listener {
    state: State,
    rx: async_channel::Receiver<()>,
}
impl Listener {
    pub async fn recv(&self) -> Result<(), async_channel::RecvError> {
        self.rx.recv().await
    }
    pub fn snapshot(&self) -> Option<Snapshot> {
        while self.rx.try_recv().is_ok() {}
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .map(|active| active.snapshot.clone())
    }
    pub fn cancel(&self, id: u64) -> bool {
        cancel(&self.state, id)
    }
}

impl Default for Hub {
    fn default() -> Self {
        let (tx, rx) = async_channel::bounded(1);
        Self {
            state: Arc::new(Mutex::new(None)),
            tx,
            rx,
        }
    }
}
impl Hub {
    /// A worker has one UI listener. Its notifications contain no task history.
    pub fn listen(&self) -> Listener {
        Listener {
            state: self.state.clone(),
            rx: self.rx.clone(),
        }
    }
    pub fn start(
        &self,
        id: u64,
        title: &str,
        presentation: Presentation,
        cancellation: Option<Cancellation>,
    ) -> Task {
        let snapshot = Snapshot {
            id,
            title: bounded(title),
            text: bounded(title),
            details: Arc::from(""),
            fraction: None,
            started: Instant::now(),
            presentation,
            cancellable: cancellation.is_some(),
            stopping: false,
        };
        *self.state.lock().unwrap_or_else(|error| error.into_inner()) = Some(Active {
            snapshot,
            cancellation,
        });
        let _ = self.tx.try_send(());
        Task {
            reporter: Reporter {
                id,
                state: self.state.clone(),
                tx: self.tx.clone(),
            },
        }
    }
}

pub struct Task {
    reporter: Reporter,
}
impl Task {
    pub fn cancelled(&self) -> bool {
        self.reporter
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .is_some_and(|active| {
                active.snapshot.id == self.reporter.id && active.snapshot.stopping
            })
    }
    pub fn run<T>(&self, operation: impl FnOnce() -> T) -> T {
        let previous = CURRENT.with(|current| current.replace(Some(self.reporter.clone())));
        let _restore = Restore(previous);
        operation()
    }
}
impl Drop for Task {
    fn drop(&mut self) {
        let mut active = self
            .reporter
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if active
            .as_ref()
            .is_some_and(|active| active.snapshot.id == self.reporter.id)
        {
            *active = None;
            let _ = self.reporter.tx.try_send(());
        }
    }
}
struct Restore(Option<Reporter>);
impl Drop for Restore {
    fn drop(&mut self) {
        CURRENT.with(|current| current.replace(self.0.take()));
    }
}

#[derive(Clone)]
pub(crate) struct Reporter {
    id: u64,
    state: State,
    tx: async_channel::Sender<()>,
}
impl Reporter {
    pub(crate) fn current() -> Option<Self> {
        CURRENT.with(|current| current.borrow().clone())
    }
    pub(crate) fn begin_command(&self) {
        self.update(|snapshot| {
            snapshot.fraction = None;
            snapshot.details = Arc::from("");
        });
    }
    fn update(&self, change: impl FnOnce(&mut Snapshot)) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(active) = state
            .as_mut()
            .filter(|active| active.snapshot.id == self.id)
        {
            change(&mut active.snapshot);
            let _ = self.tx.try_send(());
        }
    }
}

fn cancel(state: &State, id: u64) -> bool {
    let mut state = state.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(active) = state.as_mut().filter(|active| active.snapshot.id == id)
        && let Some(cancellation) = &active.cancellation
    {
        cancellation.cancel();
        active.snapshot.stopping = true;
        return true;
    }
    false
}

fn bounded(text: &str) -> Arc<str> {
    let mut end = text.len().min(LINE_LIMIT);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Arc::from(&text[..end])
}

/// Stage weights and integer parsing follow GitStandardProgressAnalyzer.java.
#[derive(Default)]
pub struct Analyzer {
    stages: [f64; 4],
}
impl Analyzer {
    pub fn analyze(&mut self, line: &str) -> Option<f32> {
        static PATTERNS: std::sync::LazyLock<[regex::Regex; 4]> = std::sync::LazyLock::new(|| {
            [
                regex::Regex::new(r"^.*(?i-u:Counting objects:) +([0-9]+).*$").unwrap(),
                regex::Regex::new(r"^.*(?i-u:Compressing objects:) +([0-9]{1,3})%.*$").unwrap(),
                regex::Regex::new(r"^.*(?i-u:(?:Receiving|Writing) objects:) +([0-9]{1,3})%.*$")
                    .unwrap(),
                regex::Regex::new(r"^.*(?i-u:Resolving deltas:) +([0-9]{1,3})%.*$").unwrap(),
            ]
        });
        for (stage, pattern) in PATTERNS.iter().enumerate() {
            if let Some(captures) = pattern.captures(line) {
                let number = captures[1].parse::<i32>().ok()?;
                self.stages[..stage].fill(1.);
                self.stages[stage] = if stage == 0 {
                    (number as f64 / 5000.).min(1.)
                } else {
                    number as f64 / 100.
                };
                let fraction = self
                    .stages
                    .iter()
                    .zip([0.05, 0.1, 0.8, 0.05])
                    .map(|(progress, weight)| progress * weight)
                    .sum::<f64>();
                return Some(fraction.clamp(0., 1.) as f32);
            }
        }
        None
    }
}

struct Lines {
    reporter: Reporter,
    analyzer: Analyzer,
    line: Vec<u8>,
    overlong: bool,
}
impl Lines {
    fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            if matches!(byte, b'\r' | b'\n') {
                self.flush();
            } else if !self.overlong {
                if self.line.len() == LINE_LIMIT {
                    self.overlong = true;
                    self.line.clear();
                } else {
                    self.line.push(byte);
                }
            }
        }
    }
    fn flush(&mut self) {
        if !self.overlong && !self.line.is_empty() {
            let text = String::from_utf8_lossy(&self.line);
            if let Some(fraction) = self.analyzer.analyze(&text) {
                let details = bounded(&text);
                self.reporter.update(|snapshot| {
                    snapshot.fraction = Some(fraction);
                    snapshot.details = details;
                });
            }
        }
        self.line.clear();
        self.overlong = false;
    }
}

/// Keep the end of stderr so forced progress cannot hide the final Git error.
pub(crate) fn read_stderr(
    mut stream: impl Read,
    limit: usize,
    reporter: Option<Reporter>,
) -> std::io::Result<(Vec<u8>, bool)> {
    let mut lines = reporter.map(|reporter| Lines {
        reporter,
        analyzer: Analyzer::default(),
        line: Vec::new(),
        overlong: false,
    });
    let mut output = Vec::with_capacity(limit);
    let mut buffer = [0; 8192];
    let mut truncated = false;
    loop {
        let count = stream.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        if let Some(lines) = &mut lines {
            lines.feed(&buffer[..count]);
        }
        if count >= limit {
            truncated |= !output.is_empty() || count > limit;
            output.clear();
            output.extend_from_slice(&buffer[count - limit..count]);
        } else {
            let excess = (output.len() + count).saturating_sub(limit);
            if excess > 0 {
                output.drain(..excess);
                truncated = true;
            }
            output.extend_from_slice(&buffer[..count]);
        }
    }
    if let Some(lines) = &mut lines {
        lines.flush();
    }
    Ok((output, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_stage_weights_skips_and_counting_semantics() {
        let mut analyzer = Analyzer::default();
        for (line, expected) in [
            ("remote: Counting objects: 1000", 0.01),
            ("Counting objects: 10000", 0.05),
            ("Compressing objects: 50% (5/10)", 0.10),
            ("Writing objects: 25%", 0.35),
            ("Resolving deltas: 80%", 0.99),
        ] {
            assert!((analyzer.analyze(line).unwrap() - expected).abs() < 0.000001);
        }
        assert_eq!(analyzer.analyze("fatal: denied"), None);
        assert_eq!(analyzer.analyze("Counting objects: 2147483648"), None);
        assert_eq!(
            Analyzer::default().analyze("receiving objects: 50%"),
            Some(0.55)
        );
        assert_eq!(
            Analyzer::default().analyze("Writing objects: 999%"),
            Some(1.)
        );
        assert_eq!(
            Analyzer::default().analyze("Compressing objects: 1000%"),
            None
        );
    }
    #[test]
    fn chunks_crlf_and_unterminated_lines_preserve_latest_state() {
        let hub = Hub::default();
        let listener = hub.listen();
        let task = hub.start(7, "Pushing", Presentation::Background, None);
        task.run(|| {
            let reporter = Reporter::current().unwrap();
            let mut lines = Lines {
                reporter,
                analyzer: Analyzer::default(),
                line: Vec::new(),
                overlong: false,
            };
            lines.feed(b"Writing ob");
            lines.feed(b"jects: 20%\r\nWriting objects: 90%");
            lines.flush();
        });
        let snapshot = listener.snapshot().unwrap();
        assert!((snapshot.fraction.unwrap() - 0.87).abs() < 0.000001);
        assert_eq!(&*snapshot.details, "Writing objects: 90%");
        drop(task);
        assert!(listener.snapshot().is_none());
        assert!(Reporter::current().is_none());
    }
    #[test]
    fn notification_queue_is_bounded_and_stale_reporters_cannot_change_new_tasks() {
        let hub = Hub::default();
        let listener = hub.listen();
        let old = hub.start(1, "Old", Presentation::Background, None);
        let stale = old.run(|| Reporter::current().unwrap());
        let current = hub.start(2, "New", Presentation::Background, None);
        for _ in 0..10000 {
            current
                .reporter
                .update(|snapshot| snapshot.fraction = Some(0.5));
        }
        assert_eq!(hub.rx.len(), 1);
        stale.update(|snapshot| snapshot.fraction = Some(0.9));
        drop(old);
        assert_eq!(listener.snapshot().unwrap().fraction, Some(0.5));
        drop(current);
        assert!(listener.snapshot().is_none());
    }
    #[test]
    fn cancellation_is_explicit_and_non_cancellable_tasks_ignore_it() {
        let hub = Hub::default();
        let listener = hub.listen();
        let token = Cancellation::new();
        let task = hub.start(1, "Read", Presentation::Background, Some(token.clone()));
        assert!(!listener.cancel(2));
        assert!(listener.cancel(1));
        assert!(token.is_cancelled());
        assert!(listener.snapshot().unwrap().stopping);
        drop(task);
        let _task = hub.start(3, "Commit", Presentation::Background, None);
        assert!(!listener.cancel(3));
        assert!(!listener.snapshot().unwrap().cancellable);
    }
    #[test]
    fn error_tail_and_oversized_lines_stay_bounded() {
        let hub = Hub::default();
        let task = hub.start(1, "Fetch", Presentation::Background, None);
        let mut bytes = vec![b'x'; 100_000];
        bytes.extend_from_slice(b"Receiving objects: 99%\nfatal: denied\n");
        let (tail, truncated) = read_stderr(&bytes[..], 1024, Some(task.reporter.clone())).unwrap();
        assert_eq!(tail.len(), 1024);
        assert!(truncated);
        assert!(tail.ends_with(b"fatal: denied\n"));
        assert_eq!(hub.listen().snapshot().unwrap().fraction, None);
    }
}

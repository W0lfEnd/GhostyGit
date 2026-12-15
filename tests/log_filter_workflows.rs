use rustgit_client::{
    git::{LOG_PAGE_SIZE, Repository},
    log_filter::{Filters, GraphOptions},
};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);

#[test]
fn unpushed_log_shows_only_commits_missing_from_every_remote_branch() {
    let fixture = Fixture::new();
    let base = fixture.commit("Base");
    let published = fixture.commit("Published on another remote");
    fixture.git(&["update-ref", "refs/remotes/second/review", &published]);
    fixture.git(&["update-ref", "refs/remotes/origin/main", &base]);
    let unpushed = fixture.commit("Local topic");
    let repo = fixture.repo();
    for (query, expected) in [
        ("", vec![unpushed.as_str()]),
        (unpushed.as_str(), vec![unpushed.as_str()]),
        (published.as_str(), Vec::new()),
    ] {
        let (commits, more) = repo
            .prepare_log(Filters {
                text: query.into(),
                unpushed_only: true,
                ..Default::default()
            })
            .unwrap()
            .page(&repo, 0)
            .unwrap();
        assert!(!more);
        assert_eq!(
            commits
                .iter()
                .map(|commit| commit.id.as_str())
                .collect::<Vec<_>>(),
            expected
        );
    }
}

struct CachedLog {
    worker: rustgit_client::worker::Worker,
    events: async_channel::Receiver<rustgit_client::worker::Event>,
    repo: Repository,
    epoch: u64,
}

impl CachedLog {
    fn new(path: &std::path::Path) -> Self {
        use rustgit_client::worker::{Request, Worker};
        let (worker, events) = Worker::new();
        assert!(worker.submit(1, None, Request::Open(path.into())));
        assert!(events.recv_blocking().unwrap().result.is_ok());
        Self {
            worker,
            events,
            repo: Repository::open(path).unwrap(),
            epoch: 1,
        }
    }
    fn filter(&mut self, filters: Filters) -> std::sync::Arc<rustgit_client::history::Page> {
        use rustgit_client::worker::{Request, Response};
        self.epoch += 1;
        assert!(self.worker.submit(
            self.epoch,
            Some(self.repo.clone()),
            Request::FilterLog(filters)
        ));
        let Response::HistoryReset(page, false, _) =
            self.events.recv_blocking().unwrap().result.unwrap()
        else {
            panic!("Expected one complete history page");
        };
        page
    }
    fn ids(&mut self, filters: Filters) -> BTreeSet<String> {
        self.filter(filters)
            .commits
            .iter()
            .map(|commit| commit.id.clone())
            .collect()
    }
}

#[test]
fn cached_graph_refreshes_after_a_new_tip_and_another_repository_opens() {
    use rustgit_client::worker::Request;
    let f = Fixture::new();
    let ids = f.graph(&[&[1, 2], &[3], &[3], &[]]);
    let mut log = CachedLog::new(&f.0);
    let filters = Filters {
        text: "keep".into(),
        ..Default::default()
    };
    let expected: BTreeSet<_> = ids.into_iter().collect();
    for graph in [
        GraphOptions::Date,
        GraphOptions::Bek,
        GraphOptions::FirstParent,
        GraphOptions::Date,
    ] {
        let result = log.ids(Filters {
            graph,
            ..filters.clone()
        });
        assert_eq!(
            result.len(),
            if graph == GraphOptions::FirstParent {
                3
            } else {
                4
            }
        );
        assert!(result.is_subset(&expected));
    }
    let added = f.commit("keep newer");
    let next = log.ids(filters.clone());
    assert!(next.contains(&added));
    assert_eq!(next.len(), 5);
    let other = Fixture::new();
    let other_id = other.commit("keep other repository");
    log.epoch += 1;
    assert!(log.worker.submit(
        log.epoch,
        Some(log.repo.clone()),
        Request::Open(other.0.clone())
    ));
    assert!(log.events.recv_blocking().unwrap().result.is_ok());
    log.repo = other.repo();
    assert_eq!(log.ids(filters), [other_id].into_iter().collect());
}

#[test]
fn cached_graph_refreshes_when_shallow_boundaries_change_without_a_new_tip() {
    let f = Fixture::new();
    f.graph(&[&[1], &[2], &[3], &[4], &[]]);
    let destination = f.0.join("shallow");
    f.git(&[
        "clone",
        "--no-local",
        "--depth=1",
        f.0.to_str().unwrap(),
        destination.to_str().unwrap(),
    ]);
    let run = |args: &[&str]| {
        let output = Command::new("git")
            .arg("-C")
            .arg(&destination)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let head = run(&["rev-parse", "HEAD"]);
    let mut log = CachedLog::new(&destination);
    let filters = Filters {
        text: "keep".into(),
        ..Default::default()
    };
    assert_eq!(log.ids(filters.clone()).len(), 1);
    run(&["fetch", "--deepen=2", "origin", "main"]);
    assert_eq!(run(&["rev-parse", "HEAD"]), head);
    assert_eq!(log.ids(filters).len(), 3);
}

#[test]
fn cached_graph_tracks_replace_ref_names_even_when_tip_object_ids_stay_the_same() {
    let f = Fixture::new();
    let ids = f.graph(&[&[1], &[2], &[3], &[]]);
    f.git(&["replace", &ids[1], &ids[3]]);
    let mut log = CachedLog::new(&f.0);
    let filters = Filters {
        text: "keep".into(),
        ..Default::default()
    };
    assert_eq!(log.ids(filters.clone()).len(), 3);
    let tips = f.git(&["rev-parse", "--revs-only", "--all", "HEAD"]);
    f.git(&["replace", "-d", &ids[1]]);
    f.git(&["replace", &ids[2], &ids[3]]);
    assert_eq!(f.git(&["rev-parse", "--revs-only", "--all", "HEAD"]), tips);
    let actual = log.ids(filters);
    assert_eq!(actual, ids.into_iter().collect());
}

#[test]
fn cached_graph_tracks_same_size_graft_edits_without_any_ref_changes() {
    let f = Fixture::new();
    let ids = f.graph(&[&[1], &[2], &[3], &[]]);
    let grafts = f.0.join(".git/info/grafts");
    fs::write(&grafts, format!("{}\n", ids[1])).unwrap();
    let mut log = CachedLog::new(&f.0);
    let filters = Filters {
        text: "keep".into(),
        ..Default::default()
    };
    assert_eq!(log.ids(filters.clone()).len(), 2);
    let before_size = fs::metadata(&grafts).unwrap().len();
    fs::write(&grafts, format!("{}\n", ids[2])).unwrap();
    assert_eq!(fs::metadata(&grafts).unwrap().len(), before_size);
    assert_eq!(log.ids(filters).len(), 3);
}

impl Fixture {
    fn new() -> Self {
        Self::with_format("sha1")
    }
    fn with_format(format: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let fixture = Self(std::env::temp_dir().join(format!(
            "rustgit-log-filter-{}-{id}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        fs::create_dir(&fixture.0).unwrap();
        fixture.git(&["init", "-b", "main", &format!("--object-format={format}")]);
        fixture.git(&["config", "user.name", "Filter Author"]);
        fixture.git(&["config", "user.email", "filter@example.invalid"]);
        fixture.git(&["config", "commit.gpgsign", "false"]);
        fixture
    }
    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }
    fn commit(&self, message: &str) -> String {
        self.git(&["commit", "--allow-empty", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }
    fn graph(&self, parents: &[&[usize]]) -> Vec<String> {
        let tree = self.git(&["write-tree"]);
        let mut ids = vec![String::new(); parents.len()];
        for node in (0..parents.len()).rev() {
            let mut command = Command::new("git");
            command.current_dir(&self.0).args([
                "commit-tree",
                &tree,
                "-m",
                &format!("keep node {node}"),
            ]);
            for &parent in parents[node] {
                command.args(["-p", &ids[parent]]);
            }
            let stamp = format!("{} +0000", 1700000000 + (parents.len() - node) * 100);
            let output = command
                .env("GIT_AUTHOR_DATE", &stamp)
                .env("GIT_COMMITTER_DATE", &stamp)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            ids[node] = String::from_utf8(output.stdout).unwrap().trim().to_owned();
        }
        self.git(&["update-ref", "refs/heads/main", &ids[0]]);
        ids
    }
    fn repo(&self) -> Repository {
        Repository::open(&self.0).unwrap()
    }
    fn commit_as(
        &self,
        name: &str,
        email: &str,
        author_time: i64,
        commit_time: i64,
        message: &str,
    ) -> String {
        let output = Command::new("git")
            .args(["commit", "--allow-empty", "-m", message])
            .current_dir(&self.0)
            .env("GIT_AUTHOR_NAME", name)
            .env("GIT_AUTHOR_EMAIL", email)
            .env("GIT_AUTHOR_DATE", format!("{author_time} +0000"))
            .env("GIT_COMMITTER_DATE", format!("{commit_time} +0000"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        self.git(&["rev-parse", "HEAD"])
    }
    fn ids(&self, filters: Filters) -> Vec<String> {
        let repo = self.repo();
        repo.prepare_log(filters)
            .unwrap()
            .page(&repo, 0)
            .unwrap()
            .0
            .into_iter()
            .map(|commit| commit.id)
            .collect()
    }
}

#[test]
fn graph_options_follow_rebased_merge_order_and_preserve_filters() {
    let f = Fixture::new();
    let ids = f.graph(&[&[1, 2], &[3], &[4], &[5], &[5], &[]]);
    let expect = |indexes: &[usize]| indexes.iter().map(|&i| ids[i].clone()).collect::<Vec<_>>();
    assert_eq!(f.ids(Filters::default()), expect(&[0, 1, 2, 3, 4, 5]));
    assert_eq!(
        f.ids(Filters {
            graph: GraphOptions::Bek,
            ..Default::default()
        }),
        expect(&[0, 2, 4, 1, 3, 5])
    );
    assert_eq!(
        f.ids(Filters {
            graph: GraphOptions::Bek,
            no_merges: true,
            ..Default::default()
        }),
        expect(&[2, 4, 1, 3, 5])
    );
    assert_eq!(
        f.ids(Filters {
            graph: GraphOptions::Bek,
            text: "node [123]".into(),
            regex: true,
            ..Default::default()
        }),
        expect(&[2, 1, 3])
    );
    assert_eq!(
        f.ids(Filters {
            graph: GraphOptions::Bek,
            branches: vec!["HEAD".into()],
            text: "node [123]".into(),
            regex: true,
            ..Default::default()
        }),
        expect(&[2, 1, 3])
    );
    assert_eq!(
        f.ids(Filters {
            graph: GraphOptions::FirstParent,
            ..Default::default()
        }),
        expect(&[0, 1, 3, 5])
    );
    assert_eq!(
        f.ids(Filters {
            graph: GraphOptions::FirstParent,
            no_merges: true,
            ..Default::default()
        }),
        expect(&[1, 3, 5])
    );
    assert_eq!(f.git(&["rev-parse", "HEAD"]), ids[0]);
    assert_eq!(f.git(&["status", "--porcelain"]), "");
}

#[test]
fn first_parent_ignores_internal_tags_but_keeps_branch_tips_and_isolated_tag_heads() {
    let f = Fixture::new();
    let ids = f.graph(&[&[2, 3], &[4], &[4], &[4], &[]]);
    f.git(&["tag", "internal", &ids[3]]);
    f.git(&["tag", "isolated", &ids[1]]);
    let filters = Filters {
        graph: GraphOptions::FirstParent,
        ..Default::default()
    };
    let actual: BTreeSet<_> = f.ids(filters.clone()).into_iter().collect();
    assert_eq!(
        actual,
        [0, 1, 2, 4]
            .map(|node| ids[node].clone())
            .into_iter()
            .collect()
    );
    f.git(&["branch", "topic", &ids[3]]);
    assert_eq!(f.ids(filters.clone()).len(), 5);
    assert_eq!(
        f.ids(Filters {
            branches: vec!["main".into()],
            ..filters.clone()
        }),
        [0, 2, 4].map(|node| ids[node].clone())
    );
    // Hashes bypass detail filters, but still use the chosen graph mode.
    f.git(&["branch", "-D", "topic"]);
    assert!(
        f.ids(Filters {
            text: ids[3][..12].into(),
            ..filters
        })
        .is_empty()
    );
}

#[test]
fn first_parent_path_filter_keeps_the_merge_that_imported_the_file_change() {
    let f = Fixture::new();
    fs::write(f.0.join("file.txt"), "base\n").unwrap();
    f.git(&["add", "file.txt"]);
    let base = f.commit("Base file");
    f.git(&["branch", "side"]);
    fs::write(f.0.join("other.txt"), "main\n").unwrap();
    f.git(&["add", "other.txt"]);
    f.commit("Main change");
    f.git(&["checkout", "side"]);
    fs::write(f.0.join("file.txt"), "from side\n").unwrap();
    f.git(&["add", "file.txt"]);
    f.commit("Side change");
    f.git(&["checkout", "main"]);
    f.git(&["merge", "--no-ff", "side", "-m", "Import side change"]);
    let merge = f.git(&["rev-parse", "HEAD"]);
    assert_eq!(
        f.ids(Filters {
            graph: GraphOptions::FirstParent,
            branches: vec!["main".into()],
            paths: vec!["file.txt".into()],
            ..Default::default()
        }),
        [merge, base]
    );
}

#[test]
fn worker_projects_dotted_edges_and_preserves_real_merge_parents_and_disk_pages() {
    use rustgit_client::worker::{Request, Response, Worker};
    for format in ["sha1", "sha256"] {
        let f = Fixture::with_format(format);
        let ids = f.graph(&[&[1, 2], &[3], &[4], &[5], &[5], &[]]);
        let repo = f.repo();
        let (worker, events) = Worker::new();
        assert!(worker.submit(1, None, Request::Open(f.0.clone())));
        assert!(events.recv_blocking().unwrap().result.is_ok());
        let mut epoch = 2;
        for graph in [
            GraphOptions::Date,
            GraphOptions::Bek,
            GraphOptions::FirstParent,
        ] {
            let filter = Filters {
                graph,
                text: "node [015]".into(),
                regex: true,
                ..Default::default()
            };
            assert!(worker.submit(epoch, Some(repo.clone()), Request::FilterLog(filter)));
            let Response::HistoryReset(page, false, _) =
                events.recv_blocking().unwrap().result.unwrap()
            else {
                panic!("Expected filtered history");
            };
            assert_eq!(
                page.commits.iter().map(|c| &c.id).collect::<Vec<_>>(),
                [0, 1, 5].map(|node| &ids[node])
            );
            assert_eq!(page.commits[0].parents, [ids[1].clone(), ids[2].clone()]);
            assert_eq!(page.commits[1].parents, [ids[3].clone()]);
            // The reference suppresses the redundant 0 -> 5 collapsed path.
            assert_eq!(page.graph[0].outgoing.len(), 1);
            assert!(!page.graph[0].outgoing[0].dotted);
            assert!(page.graph[0].arriving.is_empty());
            assert_eq!(page.graph[1].outgoing.len(), 1);
            assert!(page.graph[1].outgoing[0].dotted);
            assert!(page.graph[2].outgoing.is_empty());
            assert!(page.graph[2].incoming.is_empty());
            assert!(!page.graph[2].arriving.is_empty());
            epoch += 1;
            assert!(worker.submit(epoch, Some(repo.clone()), Request::HistoryPages(vec![0])));
            let Response::History(cached, 3, false) =
                events.recv_blocking().unwrap().result.unwrap()
            else {
                panic!("Expected cached history");
            };
            for (before, after) in page.graph.iter().zip(&cached[0].graph) {
                assert_eq!(before.arriving, after.arriving);
                assert_eq!(before.incoming, after.incoming);
                assert_eq!(before.outgoing, after.outgoing);
            }
            epoch += 1;
        }
        assert_eq!(f.git(&["rev-parse", "HEAD"]), ids[0]);
        assert_eq!(f.git(&["status", "--porcelain"]), "");
    }
}

#[test]
fn bek_pages_keep_the_complete_order_on_disk_after_refs_change() {
    let f = Fixture::new();
    let count = 475;
    let parents: Vec<_> = (0..count)
        .map(|n| {
            if n == 0 {
                vec![1, 2]
            } else if n + 2 < count {
                vec![n + 2]
            } else if n == count - 2 {
                vec![count - 1]
            } else {
                vec![]
            }
        })
        .collect();
    let rows: Vec<_> = parents.iter().map(Vec::as_slice).collect();
    let ids = f.graph(&rows);
    let repo = f.repo();
    let prepared = repo
        .prepare_log(Filters {
            graph: GraphOptions::Bek,
            ..Default::default()
        })
        .unwrap();
    let first = prepared.page(&repo, 0).unwrap();
    assert_eq!(first.0.len(), 200);
    assert!(first.1);
    f.git(&["reset", "--hard", "HEAD"]);
    f.commit("keep newer");
    let second = prepared.page(&repo, 200).unwrap();
    let last = prepared.page(&repo, 400).unwrap();
    assert_eq!(second.0.len(), 200);
    assert!(second.1);
    assert_eq!(last.0.len(), 75);
    assert!(!last.1);
    let actual: Vec<_> = first
        .0
        .iter()
        .chain(&second.0)
        .chain(&last.0)
        .map(|c| c.id.clone())
        .collect();
    let expected: Vec<_> = std::iter::once(0)
        .chain((2..count - 1).step_by(2))
        .chain((1..count - 1).step_by(2))
        .chain([count - 1])
        .map(|i| ids[i].clone())
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(prepared.page(&repo, 0).unwrap().0[0].id, ids[0]);
    assert!(prepared.page(&repo, count).unwrap().0.is_empty());
}

#[test]
fn bek_pins_reference_layout_priority_before_the_first_page() {
    let f = Fixture::new();
    let ids = f.graph(&[&[2], &[2], &[]]);
    f.git(&["update-ref", "refs/heads/topic", &ids[1]]);
    f.git(&["update-ref", "refs/remotes/origin/main", &ids[1]]);
    let repo = f.repo();
    let prepared = repo
        .prepare_log(Filters {
            graph: GraphOptions::Bek,
            ..Default::default()
        })
        .unwrap();
    f.git(&["update-ref", "refs/remotes/origin/main", &ids[0]]);
    let before: Vec<_> = prepared
        .page(&repo, 0)
        .unwrap()
        .0
        .into_iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(before, ids);
    assert_eq!(
        f.ids(Filters {
            graph: GraphOptions::Bek,
            ..Default::default()
        }),
        vec![ids[1].clone(), ids[0].clone(), ids[2].clone()]
    );
    assert_eq!(
        f.ids(Filters {
            graph: GraphOptions::Bek,
            branches: vec!["topic".into()],
            ..Default::default()
        }),
        vec![ids[1].clone(), ids[2].clone()]
    );
}

#[test]
fn bek_supports_sha256_and_shallow_merge_boundaries() {
    let f = Fixture::with_format("sha256");
    let ids = f.graph(&[&[1, 2], &[3], &[3], &[]]);
    assert_eq!(ids[0].len(), 64);
    assert_eq!(
        f.ids(Filters {
            graph: GraphOptions::Bek,
            ..Default::default()
        }),
        vec![
            ids[0].clone(),
            ids[2].clone(),
            ids[1].clone(),
            ids[3].clone()
        ]
    );
    let destination = f.0.join("shallow");
    f.git(&[
        "clone",
        "--no-local",
        "--depth=1",
        f.0.to_str().unwrap(),
        destination.to_str().unwrap(),
    ]);
    let repo = Repository::open(&destination).unwrap();
    let page = repo
        .prepare_log(Filters {
            graph: GraphOptions::Bek,
            ..Default::default()
        })
        .unwrap()
        .page(&repo, 0)
        .unwrap();
    assert_eq!(page.0.len(), 1);
    assert_eq!(page.0[0].id, ids[0]);
    assert!(!page.1);
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn branch_filter_changes_reachability_without_excluding_shared_ancestors() {
    let f = Fixture::new();
    let base = f.commit("base");
    f.git(&["branch", "feature"]);
    let main = f.commit("main only");
    f.git(&["checkout", "feature"]);
    let feature = f.commit("feature only");
    f.git(&["checkout", "main"]);
    let filters = |values: &[&str]| Filters {
        branches: values.iter().map(|value| (*value).into()).collect(),
        ..Default::default()
    };
    assert_eq!(f.ids(filters(&["HEAD"])), vec![main.clone(), base.clone()]);
    assert_eq!(
        f.ids(filters(&["feature"])),
        vec![feature.clone(), base.clone()]
    );
    let union = f.ids(filters(&["main", "feature"]));
    assert_eq!(union.len(), 3);
    assert!(union.contains(&main) && union.contains(&feature));
    assert_eq!(f.ids(filters(&["-feature"])), vec![main, base]);
    assert!(f.ids(filters(&["missing"])).is_empty());
}

#[test]
fn branch_patterns_use_whole_names_and_prefer_existing_literal_names() {
    let f = Fixture::new();
    f.commit("base");
    f.git(&["checkout", "-b", "feature/a"]);
    let feature = f.commit("feature");
    f.git(&["checkout", "main"]);
    f.git(&["checkout", "-b", "release.1"]);
    let literal = f.commit("literal");
    f.git(&["checkout", "main"]);
    f.git(&["checkout", "-b", "releaseX1"]);
    let other = f.commit("other");
    assert_eq!(
        f.ids(Filters {
            branches: vec!["feature/.*".into()],
            ..Default::default()
        })[0],
        feature
    );
    let matches = f.ids(Filters {
        branches: vec!["release.1".into()],
        ..Default::default()
    });
    assert!(matches.contains(&literal) && !matches.contains(&other));
    assert!(
        f.ids(Filters {
            branches: vec!["feature".into()],
            ..Default::default()
        })
        .is_empty()
    );
    assert!(
        f.ids(Filters {
            branches: vec!["[".into()],
            ..Default::default()
        })
        .is_empty()
    );
}

#[test]
fn text_options_match_bodies_case_regex_and_invalid_expression_fallback() {
    let f = Fixture::new();
    let lower = f.commit("fix abc\n\nunique body");
    let upper = f.commit("Fix axc");
    let bracket = f.commit("literal [ marker");
    assert_eq!(
        f.ids(Filters {
            text: "BODY".into(),
            ..Default::default()
        }),
        vec![lower.clone()]
    );
    assert!(
        f.ids(Filters {
            text: "BODY".into(),
            match_case: true,
            ..Default::default()
        })
        .is_empty()
    );
    assert!(
        f.ids(Filters {
            text: "a.c".into(),
            ..Default::default()
        })
        .is_empty()
    );
    let matches = f.ids(Filters {
        text: "^fix a.c".into(),
        regex: true,
        ..Default::default()
    });
    assert_eq!(matches.len(), 2);
    assert!(matches.contains(&upper) && matches.contains(&lower));
    assert_eq!(
        f.ids(Filters {
            text: "^fix a.c".into(),
            regex: true,
            match_case: true,
            ..Default::default()
        }),
        vec![lower]
    );
    assert_eq!(
        f.ids(Filters {
            text: "[".into(),
            regex: true,
            ..Default::default()
        }),
        vec![bracket]
    );
}

#[test]
fn multiple_hashes_bypass_branch_filters_and_do_not_include_ancestors() {
    let f = Fixture::new();
    let old = f.commit("old");
    f.commit("middle");
    let new = f.commit("new");
    let matches = f.ids(Filters {
        text: format!("{}, {}; {}", &old[..10], &new[..10], &old[..12]),
        branches: vec!["missing".into()],
        match_case: true,
        regex: true,
        ..Default::default()
    });
    assert_eq!(matches.len(), 2);
    assert!(matches.contains(&old) && matches.contains(&new));
    let needle = f.commit("message deadbeefabc");
    assert_eq!(
        f.ids(Filters {
            text: "deadbeefabc".into(),
            ..Default::default()
        }),
        vec![needle]
    );
}

#[test]
fn prepared_filter_pins_branch_tips_and_keeps_filters_after_first_page() {
    let f = Fixture::new();
    let mut child = Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(&f.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    {
        let mut input = child.stdin.take().unwrap();
        for index in 0..(LOG_PAGE_SIZE * 2 + 17) {
            let message = format!("{} {index}", if index % 2 == 0 { "keep" } else { "other" });
            write!(input, "commit refs/heads/main\ncommitter Filter Author <filter@example.invalid> {} +0000\ndata {}\n{}\n\n", 1700000000 + index, message.len(), message).unwrap();
        }
    }
    assert!(child.wait().unwrap().success());
    let repo = f.repo();
    let prepared = repo
        .prepare_log(Filters {
            text: "keep".into(),
            branches: vec!["HEAD".into()],
            ..Default::default()
        })
        .unwrap();
    let first = prepared.page(&repo, 0).unwrap();
    assert_eq!(first.0.len(), LOG_PAGE_SIZE);
    assert!(first.1);
    f.commit("keep newer");
    let second = prepared.page(&repo, LOG_PAGE_SIZE).unwrap();
    assert!(!second.1);
    let ids: std::collections::BTreeSet<_> = first
        .0
        .iter()
        .chain(&second.0)
        .map(|commit| commit.id.clone())
        .collect();
    assert_eq!(ids.len(), (LOG_PAGE_SIZE * 2 + 17).div_ceil(2));
    assert!(
        first
            .0
            .iter()
            .chain(&second.0)
            .all(|commit| commit.subject.starts_with("keep ") && commit.subject != "keep newer")
    );
    assert_eq!(prepared.page(&repo, 0).unwrap().0[0].id, first.0[0].id);
}

#[test]
fn filters_handle_empty_repositories_and_bound_untrusted_input() {
    let f = Fixture::new();
    assert!(f.ids(Filters::default()).is_empty());
    assert!(
        f.ids(Filters {
            branches: vec!["HEAD".into()],
            ..Default::default()
        })
        .is_empty()
    );
    let repo = f.repo();
    for filters in [
        Filters {
            text: "x\0y".into(),
            ..Default::default()
        },
        Filters {
            text: "x".repeat(256 * 1024 + 1),
            ..Default::default()
        },
        Filters {
            branches: vec!["HEAD\n--all".into()],
            ..Default::default()
        },
        Filters {
            branches: vec!["main".into(); 1025],
            ..Default::default()
        },
    ] {
        assert!(repo.prepare_log(filters).is_err());
    }
    assert!(
        f.ids(Filters {
            branches: vec!["--all".into()],
            ..Default::default()
        })
        .is_empty()
    );
}

#[test]
fn worker_retains_filters_across_refresh_more_and_disk_page_reads() {
    use rustgit_client::worker::{Request, Response, Worker};
    let f = Fixture::new();
    f.commit("old main");
    f.git(&["branch", "feature"]);
    f.git(&["checkout", "feature"]);
    let feature = f.commit("selected body\n\nneedle");
    f.git(&["checkout", "main"]);
    f.commit("new main");
    let repo = f.repo();
    let (worker, events) = Worker::new();
    assert!(worker.submit(1, None, Request::Open(f.0.clone())));
    assert!(events.recv_blocking().unwrap().result.is_ok());
    let filters = Filters {
        text: "NEEDLE".into(),
        branches: vec!["feature".into()],
        ..Default::default()
    };
    assert!(worker.submit(2, Some(repo.clone()), Request::FilterLog(filters.clone())));
    let Response::HistoryReset(page, false, returned) =
        events.recv_blocking().unwrap().result.unwrap()
    else {
        panic!("Expected filtered history");
    };
    assert_eq!(returned, filters);
    assert_eq!(page.commits.len(), 1);
    assert_eq!(page.commits[0].id, feature);
    assert!(worker.submit(3, Some(repo.clone()), Request::Refresh));
    let Response::Snapshot(_, snapshot, page, ..) = events.recv_blocking().unwrap().result.unwrap()
    else {
        panic!("Expected refreshed history");
    };
    assert_eq!(snapshot.branch, "main");
    assert_eq!(page.commits[0].id, feature);
    assert!(worker.submit(4, Some(repo), Request::HistoryPages(vec![0])));
    let Response::History(pages, 1, false) = events.recv_blocking().unwrap().result.unwrap() else {
        panic!("Expected cached history");
    };
    assert_eq!(pages[0].commits[0].id, feature);
}

#[test]
fn worker_restores_a_deep_commit_by_hash_under_the_current_log_filter() {
    use rustgit_client::worker::{Request, Response};
    let f = Fixture::new();
    let mut child = Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(&f.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    {
        let mut input = child.stdin.take().unwrap();
        for index in 0..LOG_PAGE_SIZE + 14 {
            let subject = if index == 0 { "target" } else { "other" };
            writeln!(
                input,
                "commit refs/heads/main\ncommitter Test <test@example.invalid> {} +0000\ndata {}\n{subject}\n",
                1700000000 + index,
                subject.len()
            )
            .unwrap();
        }
    }
    assert!(child.wait().unwrap().success());
    let target = f.git(&["rev-list", "--max-count=1", "--grep=target", "HEAD"]);
    let mut log = CachedLog::new(&f.0);
    let mut send = |request| {
        log.epoch += 1;
        assert!(
            log.worker
                .submit(log.epoch, Some(log.repo.clone()), request)
        );
        log.events.recv_blocking().unwrap().result.unwrap()
    };

    let Response::Snapshot(_, _, first, _, _, _, Some(focus)) =
        send(Request::RefreshAtCommit(target.clone()))
    else {
        panic!("Expected a focus in the second history page");
    };
    assert_eq!(first.commits.len(), LOG_PAGE_SIZE);
    assert_eq!(focus.row, LOG_PAGE_SIZE + 13);
    assert_eq!(focus.page.commits[focus.row - focus.page.offset].id, target);
    assert_eq!(focus.loaded, LOG_PAGE_SIZE + 14);
    assert!(!focus.has_more);

    let filters = Filters {
        graph: GraphOptions::FirstParent,
        text: "other".into(),
        ..Default::default()
    };
    assert!(matches!(
        send(Request::FilterLog(filters)),
        Response::HistoryReset(_, true, _)
    ));
    let Response::Snapshot(_, _, _, _, _, _, None) = send(Request::RefreshAtCommit(target)) else {
        panic!("Expected the active filter to hide the target");
    };
    assert!(matches!(
        send(Request::More(LOG_PAGE_SIZE)),
        Response::History(_, _, false)
    ));
}

#[test]
fn author_names_aliases_and_me_follow_the_reference_resolver() {
    let f = Fixture::new();
    let a = f.commit_as(
        "John Smith",
        "john.smith@example.invalid",
        1700000000,
        1700000000,
        "one",
    );
    let b = f.commit_as(
        "john.smith",
        "john.smith@example.invalid",
        1700000001,
        1700000001,
        "two",
    );
    let c = f.commit_as(
        "Other",
        "john.smith@other.invalid",
        1700000002,
        1700000002,
        "three",
    );
    let d = f.commit_as(
        "Unrelated",
        "other@example.invalid",
        1700000003,
        1700000003,
        "four",
    );
    let users = |values: &[&str]| Filters {
        users: values.iter().map(|value| (*value).into()).collect(),
        ..Default::default()
    };
    let aliases = f.ids(users(&["JOHN SMITH"]));
    assert_eq!(aliases.len(), 3);
    assert!(
        aliases.contains(&a)
            && aliases.contains(&b)
            && aliases.contains(&c)
            && !aliases.contains(&d)
    );
    f.git(&["config", "user.name", "John Smith"]);
    f.git(&["config", "user.email", "john.smith@example.invalid"]);
    // All identities with this name count as me in the reference resolver.
    assert_eq!(f.ids(users(&["*"])).len(), 3);
    assert_eq!(f.ids(users(&["Unrelated"])), vec![d]);
    assert!(f.ids(users(&["John"])).is_empty());
}

#[test]
fn authors_combine_with_text_modes_and_escape_regex_punctuation() {
    let f = Fixture::new();
    let exact = f.commit_as(
        "A [test]+",
        "a+test@example.invalid",
        1700000000,
        1700000000,
        "fix [abc]\n\nbody needle",
    );
    f.commit_as(
        "A test",
        "atest@example.invalid",
        1700000001,
        1700000001,
        "fix abc\n\nbody needle",
    );
    for (text, regex, case) in [
        ("BODY", false, false),
        ("^fix \\[abc\\]", true, false),
        ("body", false, true),
    ] {
        assert_eq!(
            f.ids(Filters {
                text: text.into(),
                regex,
                match_case: case,
                users: vec!["A [test]+".into()],
                ..Default::default()
            }),
            vec![exact.clone()]
        );
    }
    assert!(
        f.ids(Filters {
            text: "BODY".into(),
            match_case: true,
            users: vec!["A [test]+".into()],
            ..Default::default()
        })
        .is_empty()
    );
}

#[test]
fn author_catalog_reuses_storage_and_refreshes_identity_and_new_tips() {
    use std::sync::Arc;
    let f = Fixture::new();
    f.commit("one");
    let repo = f.repo();
    let first = repo.log_users(None).unwrap();
    let same = repo.log_users(Some(&first)).unwrap();
    assert!(Arc::ptr_eq(&first, &same));
    f.git(&["config", "user.name", "Changed User"]);
    let identity = repo.log_users(Some(&same)).unwrap();
    assert_eq!(identity.current.as_ref().unwrap().name, "Changed User");
    assert!(Arc::ptr_eq(&same.authors, &identity.authors));
    f.commit_as(
        "New Author",
        "new@example.invalid",
        1700000000,
        1700000000,
        "two",
    );
    let changed = repo.log_users(Some(&identity)).unwrap();
    assert_eq!(changed.authors.len(), 2);
    assert!(!Arc::ptr_eq(&identity.authors, &changed.authors));
    f.git(&["config", "user.name", ""]);
    let no_name = repo.log_users(Some(&changed)).unwrap();
    assert!(no_name.current.is_none());
    assert!(
        f.ids(Filters {
            users: vec!["*".into()],
            ..Default::default()
        })
        .is_empty()
    );
}

#[test]
fn raw_author_catalog_ignores_mailmap_and_keeps_unicode_names() {
    let f = Fixture::new();
    let id = f.commit_as(
        "Автор Ї",
        "raw@example.invalid",
        1700000000,
        1700000000,
        "raw",
    );
    fs::write(
        f.0.join(".mailmap"),
        "Mapped <mapped@example.invalid> Автор Ї <raw@example.invalid>\n",
    )
    .unwrap();
    f.git(&["config", "log.mailmap", "true"]);
    let catalog = f.repo().log_users(None).unwrap();
    assert_eq!(catalog.authors[0].name, "Автор Ї");
    assert_eq!(
        f.ids(Filters {
            users: vec!["Автор Ї".into()],
            ..Default::default()
        }),
        vec![id]
    );
    assert!(
        f.ids(Filters {
            users: vec!["Mapped".into()],
            ..Default::default()
        })
        .is_empty()
    );
}

#[test]
fn date_filter_uses_committer_time_and_strict_boundaries() {
    let f = Fixture::new();
    let start = 1700000000;
    let a = f.commit_as(
        "A",
        "a@example.invalid",
        start + 900,
        start,
        "old commit young author",
    );
    let b = f.commit_as("B", "b@example.invalid", start - 900, start + 100, "middle");
    let c = f.commit_as(
        "C",
        "c@example.invalid",
        start - 900,
        start + 200,
        "new commit old author",
    );
    assert_eq!(
        f.ids(Filters {
            after: Some(start),
            before: Some(start + 200),
            ..Default::default()
        }),
        vec![b.clone()]
    );
    assert_eq!(
        f.ids(Filters {
            after: Some(start + 100),
            ..Default::default()
        }),
        vec![c]
    );
    assert_eq!(
        f.ids(Filters {
            before: Some(start + 100),
            ..Default::default()
        }),
        vec![a]
    );
    assert!(
        f.ids(Filters {
            after: Some(start + 100),
            before: Some(start + 100),
            ..Default::default()
        })
        .is_empty()
    );
    assert!(
        f.ids(Filters {
            before: Some(0),
            ..Default::default()
        })
        .is_empty()
    );
}

#[test]
fn date_filter_does_not_prune_newer_ancestors_behind_older_commits() {
    let f = Fixture::new();
    let start = 1700000000;
    let newer = f.commit_as("A", "a@example.invalid", start, start + 100, "new ancestor");
    f.commit_as("A", "a@example.invalid", start, start, "old tip");
    assert_eq!(
        f.ids(Filters {
            after: Some(start + 50),
            ..Default::default()
        }),
        vec![newer]
    );
}

#[test]
fn paths_match_literal_deleted_names_and_support_absolute_and_directory_paths() {
    let f = Fixture::new();
    fs::create_dir(f.0.join("src")).unwrap();
    fs::write(f.0.join("src/item [1].txt"), "first").unwrap();
    f.git(&["add", "."]);
    let first = f.commit("add literal");
    fs::write(f.0.join("src/item 1.txt"), "second").unwrap();
    f.git(&["add", "."]);
    let other = f.commit("add other");
    f.git(&["mv", "src/item [1].txt", "src/renamed.txt"]);
    let renamed = f.commit("rename");
    f.git(&["rm", "src/renamed.txt"]);
    let deleted = f.commit("delete");
    let paths = |value: PathBuf| Filters {
        paths: vec![value],
        ..Default::default()
    };
    let literal = f.ids(paths("src/item [1].txt".into()));
    assert!(
        literal.contains(&first)
            && literal.contains(&renamed)
            && !literal.contains(&other)
            && !literal.contains(&deleted)
    );
    assert_eq!(literal, f.ids(paths(f.0.join("src/item [1].txt"))));
    let after_rename = f.ids(paths("src/renamed.txt".into()));
    assert!(
        after_rename.contains(&renamed)
            && after_rename.contains(&deleted)
            && !after_rename.contains(&first)
    );
    assert_eq!(f.ids(paths("src/".into())).len(), 4);
    assert!(f.ids(paths(":(exclude)*".into())).is_empty());
    assert!(f.repo().prepare_log(paths("../outside".into())).is_err());
    assert_eq!(f.ids(paths(".".into())).len(), 4);
}

#[test]
fn path_text_author_and_date_filters_intersect_and_hashes_override_them() {
    let f = Fixture::new();
    let start = 1700000000;
    fs::write(f.0.join("one.txt"), "one").unwrap();
    f.git(&["add", "."]);
    let a = f.commit_as("Alice", "alice@example.invalid", start, start, "needle");
    fs::write(f.0.join("two.txt"), "two").unwrap();
    f.git(&["add", "."]);
    f.commit_as(
        "Alice",
        "alice@example.invalid",
        start + 100,
        start + 100,
        "needle",
    );
    let filters = Filters {
        text: "NEEDLE".into(),
        users: vec!["Alice".into()],
        paths: vec!["one.txt".into()],
        after: Some(start - 1),
        before: Some(start + 1),
        ..Default::default()
    };
    assert_eq!(f.ids(filters.clone()), vec![a.clone()]);
    let mut hash = filters;
    hash.text = a[..12].into();
    hash.users = vec!["nobody".into()];
    hash.paths = vec!["missing".into()];
    hash.before = Some(start - 1);
    hash.after = None;
    assert_eq!(f.ids(hash), vec![a]);
}

#[test]
fn additional_filter_limits_reject_invalid_values_without_changing_the_repository() {
    let f = Fixture::new();
    let head = f.commit("one");
    let repo = f.repo();
    for filters in [
        Filters {
            users: vec!["x\0y".into()],
            ..Default::default()
        },
        Filters {
            users: vec!["x".into(); 1025],
            ..Default::default()
        },
        Filters {
            after: Some(-1),
            ..Default::default()
        },
        Filters {
            after: Some(10),
            before: Some(9),
            ..Default::default()
        },
        Filters {
            paths: vec!["x\0y".into()],
            ..Default::default()
        },
        Filters {
            paths: vec!["x".into(); 1025],
            ..Default::default()
        },
    ] {
        assert!(repo.prepare_log(filters).is_err());
    }
    assert_eq!(f.git(&["rev-parse", "HEAD"]), head);
    assert!(f.git(&["status", "--porcelain"]).is_empty());
}

#[test]
fn path_chooser_lists_only_existing_tracked_files_and_staged_additions() {
    let f = Fixture::new();
    fs::create_dir(f.0.join("docs")).unwrap();
    fs::write(f.0.join(".gitignore"), "ignored/\n").unwrap();
    fs::write(f.0.join("docs/tracked.txt"), "tracked").unwrap();
    fs::write(f.0.join("deleted.txt"), "deleted").unwrap();
    f.git(&["add", "."]);
    f.commit("tracked paths");
    fs::remove_file(f.0.join("deleted.txt")).unwrap();
    fs::write(f.0.join("staged.txt"), "staged").unwrap();
    f.git(&["add", "staged.txt"]);
    fs::write(f.0.join("untracked.txt"), "untracked").unwrap();
    fs::write(f.0.join("docs/untracked.txt"), "untracked").unwrap();
    fs::create_dir(f.0.join("ignored")).unwrap();
    fs::write(f.0.join("ignored/file.txt"), "ignored").unwrap();
    let repo = f.repo();
    let root = repo
        .log_path_directory(std::path::Path::new(""), 0)
        .unwrap();
    let names: Vec<_> = root
        .entries
        .iter()
        .map(|entry| entry.path.to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["docs", ".gitignore", "staged.txt"]);
    assert!(!root.more);
    let docs = repo
        .log_path_directory(std::path::Path::new("docs"), 0)
        .unwrap();
    assert_eq!(docs.entries.len(), 1);
    assert_eq!(docs.entries[0].path, PathBuf::from("docs/tracked.txt"));
    assert!(
        repo.log_path_directory(std::path::Path::new("../"), 0)
            .is_err()
    );
}

#[test]
fn path_chooser_pages_large_folders_without_losing_or_repeating_entries() {
    let f = Fixture::new();
    for index in 0..263 {
        fs::write(f.0.join(format!("file-{index:04}.txt")), "x").unwrap();
    }
    f.git(&["add", "."]);
    f.commit("many paths");
    let repo = f.repo();
    let first = repo
        .log_path_directory(std::path::Path::new(""), 0)
        .unwrap();
    let second = repo
        .log_path_directory(std::path::Path::new(""), 250)
        .unwrap();
    assert!(first.more);
    assert!(!second.more);
    assert_eq!(first.entries.len(), 250);
    assert_eq!(second.entries.len(), 13);
    let all: BTreeSet<_> = first
        .entries
        .iter()
        .chain(&second.entries)
        .map(|entry| &entry.path)
        .collect();
    assert_eq!(all.len(), 263);
}

#[test]
fn combined_filters_remain_identical_on_later_pages_and_after_a_new_matching_commit() {
    let f = Fixture::new();
    let start = 1700000000;
    let mut child = Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(&f.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    {
        let mut input = child.stdin.take().unwrap();
        for index in 0..1025 {
            let name = if index % 2 == 0 {
                "Alice <alice@example.invalid>"
            } else {
                "Bob <bob@example.invalid>"
            };
            let message = format!("needle {index}");
            let data = format!("value {index}\n");
            let path = if index % 4 == 0 {
                "src/file.txt"
            } else {
                "docs/file.txt"
            };
            write!(input,"commit refs/heads/main\nauthor {name} {} +0000\ncommitter Committer <committer@example.invalid> {} +0000\ndata {}\n{message}\nM 100644 inline {path}\ndata {}\n{data}\n",start+index,start+index,message.len(),data.len()).unwrap();
        }
    }
    assert!(child.wait().unwrap().success());
    f.git(&["reset", "--hard", "HEAD"]);
    let repo = f.repo();
    let prepared = repo
        .prepare_log(Filters {
            text: "needle".into(),
            users: vec!["Alice".into()],
            branches: vec!["HEAD".into()],
            paths: vec!["src/".into()],
            after: Some(start + 10),
            before: Some(start + 1010),
            ..Default::default()
        })
        .unwrap();
    let (first, more) = prepared.page(&repo, 0).unwrap();
    assert_eq!(first.len(), 200);
    assert!(more);
    fs::write(f.0.join("src/file.txt"), "new matching value").unwrap();
    f.git(&["add", "src/file.txt"]);
    f.commit_as(
        "Alice",
        "alice@example.invalid",
        start + 500,
        start + 500,
        "needle extra",
    );
    let (second, more) = prepared.page(&repo, 200).unwrap();
    assert_eq!(second.len(), 50);
    assert!(!more);
    let subjects: BTreeSet<_> = first
        .iter()
        .chain(&second)
        .map(|commit| commit.subject.clone())
        .collect();
    let expected: BTreeSet<_> = (12..=1008)
        .step_by(4)
        .map(|index| format!("needle {index}"))
        .collect();
    assert_eq!(subjects, expected);
}

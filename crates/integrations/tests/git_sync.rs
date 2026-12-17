//! P2：数据库仓库同步（ADR 0006 D5 / I2）。
//!
//! 断言的重点不是「能不能更新」，而是「不该动的时候一个字都没动」：
//! 脏工作区、分叉、以及 fast-forward 后的内容一致性。

use std::fs;
use std::path::{Path, PathBuf};

use git2::{IndexAddOption, Repository, Signature};
use rimsort_integrations::git::sync::{
    CheckOutcome, SyncOptions, SyncOutcome, check_repository, sync_repository,
};
use rimsort_integrations::git::{
    CloneOptions, CommitOutcome, GitErrorKind, PushOptions, clone_repo, push, stage_and_commit,
};
use tempfile::TempDir;

fn commit_file(repo: &Repository, name: &str, content: &str) {
    let workdir = repo.workdir().expect("workdir").to_path_buf();
    let path = workdir.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("建目录");
    }
    fs::write(&path, content).expect("写文件");

    let mut index = repo.index().expect("index");
    index
        .add_all(["*"].iter(), IndexAddOption::DEFAULT, None)
        .expect("stage");
    index.write().expect("index write");
    let tree_id = index.write_tree().expect("tree");
    let tree = repo.find_tree(tree_id).expect("find tree");
    let signature = Signature::now("RimSort Test", "test@example.com").expect("签名");
    let parent = repo
        .head()
        .ok()
        .and_then(|head| head.target())
        .map(|oid| repo.find_commit(oid).expect("父提交"));
    let parents: Vec<&git2::Commit<'_>> = parent.iter().collect();
    repo.commit(Some("HEAD"), &signature, &signature, name, &tree, &parents)
        .expect("commit");
}

fn seed_origin(root: &Path) -> PathBuf {
    let bare_path = root.join("origin.git");
    let bare = Repository::init_bare(&bare_path).expect("bare");
    bare.set_head("refs/heads/main").expect("HEAD");

    let work_path = root.join("seed");
    fs::create_dir_all(&work_path).expect("seed dir");
    let work = Repository::init(&work_path).expect("init");
    work.set_head("refs/heads/main").expect("head");
    commit_file(&work, "data.json", "{\"v\":1}");

    work.remote("origin", bare_path.to_str().expect("utf8"))
        .expect("remote");
    let mut remote = work.find_remote("origin").expect("find remote");
    remote
        .push(&["refs/heads/main:refs/heads/main"], None)
        .expect("push");
    bare_path
}

fn setup() -> (TempDir, PathBuf, PathBuf, PathBuf) {
    let temp = TempDir::new().expect("tempdir");
    let origin = seed_origin(temp.path());
    let a = temp.path().join("a");
    let b = temp.path().join("b");
    clone_repo(origin.to_str().expect("utf8"), &a, &CloneOptions::default()).expect("clone a");
    clone_repo(origin.to_str().expect("utf8"), &b, &CloneOptions::default()).expect("clone b");
    (temp, origin, a, b)
}

fn commit_and_push(repo_path: &Path, file: &str, content: &str) {
    let repo = Repository::open(repo_path).expect("打开仓库");
    fs::write(repo_path.join(file), content).expect("写文件");
    let outcome = stage_and_commit(
        &repo,
        &format!("update {file}"),
        Some(("RimSort Test", "test@example.com")),
    )
    .expect("提交");
    assert!(matches!(outcome, CommitOutcome::Committed(_)), "应产生提交");
    push(
        &repo,
        &PushOptions {
            remote: "origin".to_string(),
            branch: Some("main".to_string()),
            ..PushOptions::default()
        },
    )
    .expect("push");
}

#[test]
fn sync_fast_forwards_when_upstream_has_new_commits() {
    let (_temp, _origin, a, b) = setup();
    commit_and_push(&b, "data.json", "{\"v\":2}");

    let outcome = sync_repository(&a, &SyncOptions::new()).expect("同步");
    assert!(
        matches!(outcome, SyncOutcome::Updated { .. }),
        "应为 fast-forward：{outcome:?}"
    );
    assert_eq!(
        fs::read_to_string(a.join("data.json")).expect("读文件"),
        "{\"v\":2}"
    );

    let again = sync_repository(&a, &SyncOptions::new()).expect("再次同步");
    assert!(matches!(again, SyncOutcome::UpToDate { .. }));
}

#[test]
fn sync_refuses_to_overwrite_uncommitted_changes() {
    let (_temp, _origin, a, b) = setup();
    fs::write(a.join("data.json"), "{\"local\":true}").expect("本地改动");
    commit_and_push(&b, "data.json", "{\"v\":2}");

    let err = sync_repository(&a, &SyncOptions::new()).expect_err("脏工作区应拒绝");
    assert_eq!(err.kind(), GitErrorKind::DirtyWorkTree);
    assert_eq!(
        fs::read_to_string(a.join("data.json")).expect("读文件"),
        "{\"local\":true}",
        "拒绝后本地内容必须原样保留（I2）"
    );
}

#[test]
fn sync_reports_diverged_without_merging() {
    let (_temp, _origin, a, b) = setup();

    let repo = Repository::open(&a).expect("打开 a");
    fs::write(a.join("local.txt"), "local").expect("写本地文件");
    let outcome = stage_and_commit(
        &repo,
        "local only",
        Some(("RimSort Test", "test@example.com")),
    )
    .expect("本地提交");
    assert!(matches!(outcome, CommitOutcome::Committed(_)));
    let local_head = repo.head().expect("head").target().expect("oid");

    commit_and_push(&b, "data.json", "{\"v\":2}");

    let err = sync_repository(&a, &SyncOptions::new()).expect_err("分叉应拒绝");
    assert_eq!(err.kind(), GitErrorKind::Diverged);

    let head_now = Repository::open(&a)
        .expect("重新打开")
        .head()
        .expect("head")
        .target()
        .expect("oid");
    assert_eq!(head_now, local_head, "分叉时不能移动本地 HEAD");
    assert!(a.join("local.txt").is_file());
}

#[test]
fn check_reports_up_to_date_and_update_available_without_writing() {
    let (_temp, _origin, a, b) = setup();
    let before = Repository::open(&a)
        .expect("打开 a")
        .head()
        .expect("head")
        .target()
        .expect("oid");

    let outcome = check_repository(&a, &SyncOptions::new()).expect("检查");
    assert!(
        matches!(outcome, CheckOutcome::UpToDate { .. }),
        "{outcome:?}"
    );

    commit_and_push(&b, "data.json", "{\"v\":2}");
    let outcome = check_repository(&a, &SyncOptions::new()).expect("再检查");
    match outcome {
        CheckOutcome::UpdateAvailable { behind, .. } => assert_eq!(behind, 1),
        other => panic!("应为可更新：{other:?}"),
    }
    assert_eq!(
        fs::read_to_string(a.join("data.json")).expect("读文件"),
        "{\"v\":1}",
        "检查不能改工作区内容"
    );
    let after = Repository::open(&a)
        .expect("重新打开")
        .head()
        .expect("head")
        .target()
        .expect("oid");
    assert_eq!(after, before, "检查不能移动本地 HEAD");

    // 脏工作区不影响只读检查的「远端领先」判断。
    fs::write(a.join("data.json"), "{\"local\":true}").expect("本地改动");
    let outcome = check_repository(&a, &SyncOptions::new()).expect("脏工作区检查");
    assert!(matches!(
        outcome,
        CheckOutcome::UpdateAvailable { behind: 1, .. }
    ));
}

#[test]
fn check_reports_ahead_and_diverged() {
    let (_temp, _origin, a, _b) = setup();
    let repo = Repository::open(&a).expect("打开 a");
    fs::write(a.join("local.txt"), "local").expect("写文件");
    stage_and_commit(
        &repo,
        "local only",
        Some(("RimSort Test", "test@example.com")),
    )
    .expect("提交");
    let outcome = check_repository(&a, &SyncOptions::new()).expect("检查");
    assert!(matches!(outcome, CheckOutcome::Ahead { .. }), "{outcome:?}");

    let (_temp2, _origin2, a2, b2) = setup();
    let repo2 = Repository::open(&a2).expect("打开 a2");
    fs::write(a2.join("local.txt"), "local").expect("写文件");
    stage_and_commit(
        &repo2,
        "local only",
        Some(("RimSort Test", "test@example.com")),
    )
    .expect("提交");
    commit_and_push(&b2, "data.json", "{\"v\":2}");
    let outcome = check_repository(&a2, &SyncOptions::new()).expect("分叉检查");
    match outcome {
        CheckOutcome::Diverged { ahead, behind } => {
            assert_eq!(ahead, 1);
            assert_eq!(behind, 1);
        }
        other => panic!("应为分叉：{other:?}"),
    }
}

#[test]
fn sync_reports_local_ahead_without_touching_worktree() {
    let (_temp, _origin, a, _b) = setup();
    let repo = Repository::open(&a).expect("打开 a");
    fs::write(a.join("local.txt"), "local").expect("写文件");
    stage_and_commit(
        &repo,
        "local only",
        Some(("RimSort Test", "test@example.com")),
    )
    .expect("提交");

    let outcome = sync_repository(&a, &SyncOptions::new()).expect("同步");
    assert!(
        matches!(outcome, SyncOutcome::Ahead { .. }),
        "应为本地领先：{outcome:?}"
    );
    assert!(a.join("local.txt").is_file());
}

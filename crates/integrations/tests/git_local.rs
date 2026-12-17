//! P0：git2 基础操作与模组安装（不联网，本地 bare 仓库即 file 传输）。
//!
//! 覆盖 ADR 0006 的 D1 / D6 / D8 与 I2 / I3：
//! clone → commit → push、目标目录保护、取消、About.xml 校验、ZIP 单层包装拆解。

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use git2::{IndexAddOption, Repository, Signature};
use rimsort_integrations::CancelToken;
use rimsort_integrations::git::install::{
    InstallOptions, ZipConflictPolicy, ZipInstallError, install_from_git, install_from_zip,
    install_zip_package,
};
use rimsort_integrations::git::{
    CloneOptions, CommitOutcome, GitErrorKind, GitOptions, PushOptions, clone_repo, push,
    stage_and_commit,
};
use tempfile::TempDir;

fn init_repo(path: &Path) -> Repository {
    fs::create_dir_all(path).expect("建目录");
    let repo = Repository::init(path).expect("init");
    repo.set_head("refs/heads/main").expect("设置 HEAD");
    repo
}

fn commit_file(repo: &Repository, name: &str, content: &str) {
    let workdir = repo.workdir().expect("workdir").to_path_buf();
    let path = workdir.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("建父目录");
    }
    fs::write(&path, content).expect("写文件");

    let mut index = repo.index().expect("index");
    index
        .add_all(["*"].iter(), IndexAddOption::DEFAULT, None)
        .expect("stage");
    index.write().expect("写 index");
    let tree_id = index.write_tree().expect("write tree");
    let tree = repo.find_tree(tree_id).expect("tree");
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

fn push_to(repo: &Repository, bare: &Path) {
    repo.remote("origin", bare.to_str().expect("utf8 路径"))
        .expect("加 remote");
    let mut remote = repo.find_remote("origin").expect("remote");
    remote
        .push(&["refs/heads/main:refs/heads/main"], None)
        .expect("push");
}

/// 建一个 bare 仓库当 origin，并推入若干文件。
fn seed_origin(root: &Path, files: &[(&str, &str)]) -> PathBuf {
    let bare_path = root.join("origin.git");
    let bare = Repository::init_bare(&bare_path).expect("init bare");
    bare.set_head("refs/heads/main").expect("bare HEAD");

    let work = init_repo(&root.join("seed"));
    for (name, content) in files {
        commit_file(&work, name, content);
    }
    push_to(&work, &bare_path);
    bare_path
}

#[test]
fn clones_commits_and_pushes_to_local_bare_repo() {
    let temp = TempDir::new().expect("tempdir");
    let origin = seed_origin(
        temp.path(),
        &[
            ("README.md", "hello"),
            ("About/About.xml", "<ModMetaData/>"),
        ],
    );

    let dest = temp.path().join("clone");
    let outcome = clone_repo(
        origin.to_str().expect("utf8"),
        &dest,
        &CloneOptions::shallow(),
    )
    .expect("clone");
    assert!(outcome.head.is_some(), "浅克隆也应有 HEAD");
    assert!(
        !outcome.shallow,
        "本地 file 传输不支持 shallow，应回退为完整克隆"
    );
    assert_eq!(
        fs::read_to_string(dest.join("README.md")).expect("读文件"),
        "hello"
    );

    let repo = Repository::open(&dest).expect("打开");
    fs::write(dest.join("README.md"), "hello v2").expect("改文件");
    let commit = stage_and_commit(
        &repo,
        "update readme",
        Some(("RimSort Test", "test@example.com")),
    )
    .expect("提交");
    let CommitOutcome::Committed(info) = commit else {
        panic!("应产生提交");
    };
    assert_eq!(info.summary, "update readme");

    push(
        &repo,
        &PushOptions {
            remote: "origin".to_string(),
            branch: Some("main".to_string()),
            ..PushOptions::default()
        },
    )
    .expect("push");

    let bare = Repository::open(&origin).expect("打开 bare");
    let head = bare
        .find_reference("refs/heads/main")
        .expect("ref")
        .target()
        .expect("oid");
    let summary = bare
        .find_commit(head)
        .expect("commit")
        .summary()
        .ok()
        .flatten()
        .unwrap_or_default()
        .to_string();
    assert_eq!(summary, "update readme");
}

#[test]
fn failed_clone_leaves_no_partial_directory() {
    let temp = TempDir::new().expect("tempdir");
    let missing = temp.path().join("missing-origin");

    let dest = temp.path().join("clone");
    clone_repo(
        missing.to_str().expect("utf8"),
        &dest,
        &CloneOptions::default(),
    )
    .expect_err("源不存在时克隆应失败");
    assert!(!dest.exists(), "失败后不应留下半成品目录");

    let existing = temp.path().join("existing");
    fs::create_dir(&existing).expect("建空目录");
    clone_repo(
        missing.to_str().expect("utf8"),
        &existing,
        &CloneOptions::default(),
    )
    .expect_err("源不存在时克隆应失败");
    assert!(existing.exists(), "调用方预先建的空目录应保留");
    assert_eq!(
        fs::read_dir(&existing).expect("读目录").count(),
        0,
        "目录内容应被清理干净"
    );
}

#[test]
fn commit_without_changes_reports_no_changes() {
    let temp = TempDir::new().expect("tempdir");
    let origin = seed_origin(temp.path(), &[("README.md", "hello")]);
    let dest = temp.path().join("clone");
    clone_repo(
        origin.to_str().expect("utf8"),
        &dest,
        &CloneOptions::shallow(),
    )
    .expect("clone");

    let repo = Repository::open(&dest).expect("打开");
    let outcome =
        stage_and_commit(&repo, "noop", Some(("RimSort Test", "test@example.com"))).expect("提交");
    assert_eq!(outcome, CommitOutcome::NoChanges);
}

#[test]
fn clone_refuses_non_empty_directory() {
    let temp = TempDir::new().expect("tempdir");
    let origin = seed_origin(temp.path(), &[("README.md", "hello")]);
    let dest = temp.path().join("occupied");
    fs::create_dir(&dest).expect("建目录");
    fs::write(dest.join("keep.txt"), "keep").expect("写文件");

    let err = clone_repo(
        origin.to_str().expect("utf8"),
        &dest,
        &CloneOptions::shallow(),
    )
    .expect_err("不应覆盖");
    assert_eq!(err.kind(), GitErrorKind::PathNotEmpty);
    assert!(dest.join("keep.txt").is_file());
}

#[test]
fn cancelled_clone_leaves_no_partial_directory() {
    let temp = TempDir::new().expect("tempdir");
    let origin = seed_origin(temp.path(), &[("README.md", "hello")]);
    let dest = temp.path().join("cancelled");

    let token = CancelToken::new();
    token.cancel();
    let options = CloneOptions {
        git: GitOptions::default().with_cancel(token),
        ..CloneOptions::shallow()
    };
    let err = clone_repo(origin.to_str().expect("utf8"), &dest, &options).expect_err("应取消");
    assert_eq!(err.kind(), GitErrorKind::Cancelled);
    assert!(!dest.exists(), "取消后不应留下半克隆目录");
}

#[test]
fn installs_mod_only_when_about_xml_exists() {
    let temp = TempDir::new().expect("tempdir");
    let origin = seed_origin(
        temp.path(),
        &[
            ("About/About.xml", "<ModMetaData/>"),
            ("Defs/Thing.xml", "<Defs/>"),
        ],
    );
    let target = temp.path().join("mods/Example");
    let installed = install_from_git(
        origin.to_str().expect("utf8"),
        &target,
        &InstallOptions::new(),
    )
    .expect("安装");
    assert!(target.join("About/About.xml").is_file());
    assert!(installed.commit.is_some());

    let leftovers: Vec<String> = fs::read_dir(temp.path().join("mods"))
        .expect("列目录")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".rimsort-install-"))
        .collect();
    assert!(leftovers.is_empty(), "临时目录未清理：{leftovers:?}");
}

#[test]
fn install_rejects_repo_without_about_xml_and_leaves_target_absent() {
    let temp = TempDir::new().expect("tempdir");
    let origin = seed_origin(temp.path(), &[("README.md", "not a mod")]);
    let target = temp.path().join("mods/NotAMod");

    let err = install_from_git(
        origin.to_str().expect("utf8"),
        &target,
        &InstallOptions::new(),
    )
    .expect_err("缺少 About.xml");
    assert_eq!(err.kind(), GitErrorKind::MissingAboutXml);
    assert!(!target.exists(), "校验失败不应创建目标目录");
}

#[test]
fn zip_install_unwraps_single_top_level_directory() {
    let temp = TempDir::new().expect("tempdir");
    let zip_path = temp.path().join("Example-1.0.zip");
    write_zip(
        &zip_path,
        &[
            ("Example-1.0/About/About.xml", "<ModMetaData/>"),
            ("Example-1.0/Defs/Thing.xml", "<Defs/>"),
        ],
    );

    let target = temp.path().join("mods/Example");
    let installed = install_from_zip(&zip_path, &target).expect("安装 zip");
    assert!(target.join("About/About.xml").is_file());
    assert!(target.join("Defs/Thing.xml").is_file());
    assert!(installed.commit.is_none());
}

#[test]
fn zip_package_installs_bare_and_multi_mods_and_skips_escape_entries() {
    let temp = TempDir::new().expect("tempdir");
    let local = temp.path().join("mods");
    fs::create_dir_all(&local).expect("建 mods");
    let backups = temp.path().join("backups/mods");

    let bare_zip = temp.path().join("bare.zip");
    write_zip(
        &bare_zip,
        &[
            ("About/About.xml", "<ModMetaData/>"),
            ("Defs/A.xml", "<Defs/>"),
            ("../escape.txt", "evil"),
        ],
    );
    let outcome = install_zip_package(
        &bare_zip,
        &local,
        Some("BareMod"),
        ZipConflictPolicy::Abort,
        &backups,
        None,
    )
    .expect("安装裸模组");
    assert_eq!(outcome.installed, vec!["BareMod"]);
    assert!(local.join("BareMod/About/About.xml").is_file());
    assert!(!temp.path().join("escape.txt").exists());

    let multi_zip = temp.path().join("multi.zip");
    write_zip(
        &multi_zip,
        &[
            ("Alpha/About/About.xml", "<ModMetaData/>"),
            ("Alpha/Defs/a.txt", "a"),
            ("Beta/About/About.xml", "<ModMetaData/>"),
            ("Beta/Defs/b.txt", "b"),
            ("loose.txt", "ignored"),
        ],
    );
    let outcome = install_zip_package(
        &multi_zip,
        &local,
        Some("ignored-name"),
        ZipConflictPolicy::Abort,
        &backups,
        None,
    )
    .expect("安装多模组");
    assert_eq!(outcome.installed, vec!["Alpha", "Beta"]);
    assert!(local.join("Alpha/About/About.xml").is_file());
    assert!(local.join("Beta/Defs/b.txt").is_file());
}

#[test]
fn zip_package_rejects_archive_without_about_xml() {
    let temp = TempDir::new().expect("tempdir");
    let local = temp.path().join("mods");
    fs::create_dir_all(&local).expect("建 mods");
    let zip_path = temp.path().join("bad.zip");
    write_zip(&zip_path, &[("README.md", "not a mod")]);
    let error = install_zip_package(
        &zip_path,
        &local,
        Some("Bad"),
        ZipConflictPolicy::Abort,
        &temp.path().join("backups/mods"),
        None,
    )
    .expect_err("缺少 About.xml");
    assert!(matches!(
        error,
        ZipInstallError::Git(err) if err.kind() == GitErrorKind::MissingAboutXml
    ));
    assert!(!local.join("Bad").exists());
}

#[test]
fn zip_package_abort_reports_conflicts_without_writing() {
    let temp = TempDir::new().expect("tempdir");
    let local = temp.path().join("mods");
    let existing = local.join("Alpha");
    fs::create_dir_all(&existing).expect("建现有模组");
    fs::write(existing.join("old.txt"), "old").expect("写旧文件");
    let zip_path = temp.path().join("alpha.zip");
    write_zip(
        &zip_path,
        &[
            ("Alpha/About/About.xml", "<ModMetaData/>"),
            ("Alpha/new.txt", "new"),
            ("Beta/About/About.xml", "<ModMetaData/>"),
        ],
    );
    let error = install_zip_package(
        &zip_path,
        &local,
        None,
        ZipConflictPolicy::Abort,
        &temp.path().join("backups/mods"),
        None,
    )
    .expect_err("应冲突");
    match error {
        ZipInstallError::Conflict { conflicts } => assert_eq!(conflicts, vec!["Alpha"]),
        other => panic!("期望冲突，实际 {other}"),
    }
    assert_eq!(
        fs::read_to_string(existing.join("old.txt")).expect("旧文件"),
        "old"
    );
    assert!(!existing.join("new.txt").exists());
    assert!(!local.join("Beta").exists(), "abort 不应写入任何目标");
}

#[test]
fn zip_package_skip_and_overwrite_merge_files_and_backup() {
    let temp = TempDir::new().expect("tempdir");
    let local = temp.path().join("mods");
    let backups = temp.path().join("backups/mods");
    let existing = local.join("Alpha");
    fs::create_dir_all(existing.join("Defs")).expect("建现有模组");
    fs::write(existing.join("Defs/shared.xml"), "old").expect("旧文件");
    fs::write(existing.join("keep.txt"), "keep").expect("旧保留文件");
    let zip_path = temp.path().join("alpha.zip");
    write_zip(
        &zip_path,
        &[
            ("Alpha/About/About.xml", "<ModMetaData/>"),
            ("Alpha/Defs/shared.xml", "new"),
            ("Alpha/Defs/added.xml", "added"),
        ],
    );

    let outcome = install_zip_package(
        &zip_path,
        &local,
        None,
        ZipConflictPolicy::Skip,
        &backups,
        None,
    )
    .expect("skip 安装");
    assert_eq!(outcome.skipped_files, 1);
    assert_eq!(outcome.overwritten_files, 0);
    assert_eq!(
        fs::read_to_string(existing.join("Defs/shared.xml")).expect("旧文件"),
        "old"
    );
    assert!(existing.join("Defs/added.xml").is_file());
    assert!(existing.join("About/About.xml").is_file());

    let outcome = install_zip_package(
        &zip_path,
        &local,
        None,
        ZipConflictPolicy::Overwrite,
        &backups,
        None,
    )
    .expect("overwrite 安装");
    assert_eq!(outcome.overwritten_files, 3);
    assert_eq!(
        fs::read_to_string(existing.join("Defs/shared.xml")).expect("覆盖后"),
        "new"
    );
    assert_eq!(
        fs::read_to_string(existing.join("keep.txt")).expect("保留原文件"),
        "keep"
    );
    let backup_name = outcome.backup_name.expect("应有备份");
    let backup_dir = backups.join(&backup_name);
    assert!(backup_dir.join("Alpha/Defs/shared.xml").is_file());
    assert_eq!(
        fs::read_to_string(backup_dir.join("Alpha/Defs/shared.xml")).expect("备份内容"),
        "old"
    );
}

#[test]
fn zip_package_overwrite_rolls_back_and_restores_backup_on_failure() {
    let temp = TempDir::new().expect("tempdir");
    let local = temp.path().join("mods");
    let backups = temp.path().join("backups/mods");
    let existing = local.join("Alpha");
    fs::create_dir_all(&existing).expect("建现有模组");
    fs::write(existing.join("a.txt"), "old-a").expect("旧文件");
    fs::write(existing.join("blocked"), "file-blocking-dir").expect("占位文件");
    let zip_path = temp.path().join("alpha.zip");
    write_zip(
        &zip_path,
        &[
            ("Alpha/About/About.xml", "<ModMetaData/>"),
            ("Alpha/a.txt", "new-a"),
            ("Alpha/blocked/x.txt", "boom"),
        ],
    );
    let error = install_zip_package(
        &zip_path,
        &local,
        None,
        ZipConflictPolicy::Overwrite,
        &backups,
        None,
    )
    .expect_err("应失败");
    assert!(matches!(error, ZipInstallError::Git(_)));
    assert_eq!(
        fs::read_to_string(existing.join("a.txt")).expect("回滚后原文件"),
        "old-a"
    );
    assert_eq!(
        fs::read_to_string(existing.join("blocked")).expect("占位文件恢复"),
        "file-blocking-dir"
    );
    assert!(!existing.join("About/About.xml").exists());
    assert!(!backups.exists() || fs::read_dir(&backups).expect("备份目录").next().is_none());
}

fn write_zip(path: &Path, entries: &[(&str, &str)]) {
    let file = fs::File::create(path).expect("建 zip");
    let mut writer = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, content) in entries {
        writer.start_file(*name, options).expect("start_file");
        writer.write_all(content.as_bytes()).expect("写 zip 条目");
    }
    writer.finish().expect("完成 zip");
}

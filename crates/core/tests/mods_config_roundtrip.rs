//! `ModsConfig.xml` 读写保真（H8 / ADR 0002 I1、D3、D4、D5）。
//!
//! 断言口径是**字节级**的：读入→不改→写回必须与输入完全一致；改写列表时条目统一
//! 写规范小写 packageId（与 RimWorld 保存格式及 Python 版 `CaseInsensitiveStr` 一致，
//! 避免游戏把混合大小写的本体 / DLC 再追加一份）。
//!
//! 不联网、不碰真实游戏目录（H14）。

use std::path::{Path, PathBuf};

use rimsort_core::{ModEntry, ModsConfig};

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mods_config/ModsConfig.xml")
}

fn fixture_bytes() -> Vec<u8> {
    std::fs::read(fixture_path()).expect("读 fixture")
}

fn fixture_text() -> String {
    String::from_utf8(fixture_bytes()).expect("fixture 是 UTF-8")
}

fn parse_fixture() -> ModsConfig {
    ModsConfig::from_file(&fixture_path()).expect("解析 fixture")
}

/// 每个用例一个独立临时目录，跑完删除（H14）。
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-modsconfig-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("系统时间应晚于 UNIX_EPOCH")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn roundtrip_without_edits_is_byte_identical() {
    let config = parse_fixture();
    assert_eq!(
        config.render(),
        fixture_text(),
        "读入→不改→写回必须与输入逐字一致（H8）"
    );
}

#[test]
fn reordering_only_changes_the_order() {
    let mut config = parse_fixture();
    let mut reversed: Vec<ModEntry> = config.active_mods().to_vec();
    reversed.reverse();
    config.set_active_mods(reversed);

    let rendered = config.render();
    assert!(
        !rendered.contains("Ludeon.RimWorld") && !rendered.contains("Bob.Tools"),
        "改写列表时不得保留混合大小写条目：{rendered}"
    );
    assert!(rendered.contains("<li>ludeon.rimworld</li>"));
    assert!(rendered.contains("<li>brrainz.harmony</li>"));
    assert!(rendered.contains("<li>bob.tools</li>"));

    let bob = rendered.find("bob.tools").expect("bob.tools 还在");
    let harmony = rendered.find("brrainz.harmony").expect("harmony 还在");
    let ludeon = rendered.find("ludeon.rimworld").expect("ludeon 还在");
    assert!(bob < harmony && harmony < ludeon, "顺序应反转：{rendered}");

    // 已知扩展与未知字段不受影响。
    assert!(rendered.contains("<li>ludeon.rimworld.royalty</li>"));
    assert!(rendered.contains("<modListVersion>7</modListVersion>"));
}

#[test]
fn added_and_removed_entries_are_normalized() {
    let mut config = parse_fixture();
    config.set_active_mods(["  New.Mod  ", "Ludeon.RimWorld"]);

    let rendered = config.render();
    assert!(
        rendered.contains("<li>new.mod</li>"),
        "新条目应去掉首尾空白并写成规范小写：{rendered}"
    );
    assert!(rendered.contains("<li>ludeon.rimworld</li>"));
    assert!(
        !rendered.contains("brrainz.harmony"),
        "被移除的条目不应出现"
    );
    assert!(!rendered.contains("Bob.Tools"));
}

#[test]
fn rewriting_normalizes_case_to_canonical_lowercase() {
    let mut config = parse_fixture();
    config.set_active_mods(["Ludeon.RimWorld", "brrainz.harmony", "Bob.Tools"]);

    let expected = fixture_text()
        .replace("<li>Ludeon.RimWorld</li>", "<li>ludeon.rimworld</li>")
        .replace("<li>Bob.Tools</li>", "<li>bob.tools</li>");
    assert_eq!(
        config.render(),
        expected,
        "大小写差异也应按规范小写重写，其余字段与缩进保持原样"
    );
}

#[test]
fn bom_and_crlf_input_are_normalized_to_lf_without_bom() {
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(&fixture_text().replace('\n', "\r\n").into_bytes());

    let config = ModsConfig::parse(&bytes, Path::new("ModsConfig.xml")).expect("BOM + CRLF 可解析");
    let rendered = config.render();

    assert!(
        !rendered.as_bytes().starts_with(&[0xEF, 0xBB, 0xBF]),
        "不写 BOM"
    );
    assert!(!rendered.contains('\r'), "只写 LF");
    assert_eq!(rendered, fixture_text());
}

#[test]
fn unknown_fields_keep_their_position() {
    let config = parse_fixture();
    let rendered = config.render();

    let expansions = rendered
        .find("</knownExpansions>")
        .expect("有 knownExpansions");
    let unknown = rendered.find("<modListVersion>").expect("未知字段应保留");
    let root_end = rendered.find("</ModsConfigData>").expect("有根结束标签");
    assert!(
        expansions < unknown && unknown < root_end,
        "未知字段应留在原位置：{rendered}"
    );
    assert_eq!(config.extra().count(), 1);
}

#[test]
fn empty_active_list_writes_an_empty_element() {
    let mut config = parse_fixture();
    config.set_active_mods(Vec::<String>::new());

    let rendered = config.render();
    assert!(
        rendered.contains("<activeMods/>"),
        "空列表应写成空元素：{rendered}"
    );
    assert!(!rendered.contains("<li>Ludeon.RimWorld</li>"));
}

#[test]
fn written_file_reads_back_semantically_equal() {
    let dir = TempDir::new("write");
    let target = dir.path().join("Config").join("ModsConfig.xml");
    let config = parse_fixture();

    config.write_to(&target).expect("写回应成功");
    let bytes = std::fs::read(&target).expect("读回");
    assert_eq!(bytes, config.render().into_bytes());

    let reread = ModsConfig::parse(&bytes, &target).expect("再次解析");
    assert_eq!(reread.version(), config.version());
    assert_eq!(reread.active_mods(), config.active_mods());
    assert_eq!(reread.known_expansions(), config.known_expansions());
    assert_eq!(reread.render(), config.render(), "二次写回应幂等");
}

#[test]
fn first_write_back_creates_a_backup_of_the_original() {
    let dir = TempDir::new("backup");
    let target = dir.path().join("Config").join("ModsConfig.xml");
    let backup_dir = dir.path().join("backups");

    let original = parse_fixture();
    original.write_to(&target).expect("首次写");

    let mut edited = parse_fixture();
    edited.set_active_mods(["Ludeon.RimWorld"]);
    edited
        .write_to_with_backup(&target, &backup_dir)
        .expect("带备份写回");

    let backups: Vec<PathBuf> = std::fs::read_dir(&backup_dir)
        .expect("备份目录应存在")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    assert_eq!(backups.len(), 1, "一次写回应只产生一份备份");
    assert_eq!(
        std::fs::read(&backups[0]).expect("读备份"),
        fixture_bytes(),
        "备份必须是写回前的原文件"
    );

    let after = ModsConfig::from_file(&target).expect("读回改写后的文件");
    assert_eq!(after.active_mods().len(), 1);
    assert_eq!(after.active_mods()[0].as_str(), "ludeon.rimworld");
}

#[test]
fn backup_is_skipped_when_target_does_not_exist() {
    let dir = TempDir::new("nobackup");
    let target = dir.path().join("Config").join("ModsConfig.xml");
    let backup_dir = dir.path().join("backups");

    ModsConfig::new("1.5.4104")
        .write_to_with_backup(&target, &backup_dir)
        .expect("新建文件应成功");
    assert!(target.is_file());
    assert!(!backup_dir.exists(), "没有旧文件时不该产生备份目录");
}

#[test]
fn new_config_can_be_written_and_read_back() {
    let dir = TempDir::new("fresh");
    let target = dir.path().join("ModsConfig.xml");

    let mut config = ModsConfig::new("1.6.0");
    config.set_active_mods(["ludeon.rimworld"]);
    config.set_known_expansions(["ludeon.rimworld.royalty"]);
    config.write_to(&target).expect("写新文件");

    let reread = ModsConfig::from_file(&target).expect("读回");
    assert_eq!(reread.version(), "1.6.0");
    assert_eq!(reread.active_mods()[0].as_str(), "ludeon.rimworld");
    assert_eq!(reread.known_expansions().len(), 1);
    assert_eq!(reread.extra().count(), 0, "新建文件不应凭空出现未知字段");
}

//! 图片转 DDS 的领域规则（ADR 0023）。
//!
//! 这里只做纯文件系统规划：选定模组 `Textures/` 目录下的 PNG、计算同名 `.dds`
//! 目标与覆盖策略、返回跳过原因。调用 TODDS、暂存目录与原子替换由 server /
//! integrations 负责（H4 / H5）；规划结果里的 `file` 是模组内相对路径，不含真实
//! 绝对路径（H12）。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub mod estimate;
pub mod manifest;
pub mod state;

use crate::mods::{ListedMod, ModType};

/// 输出 DDS 格式。TODDS 只支持 BC1 / BC7（没有 BC3），`Auto` 对应现有
/// `optimized` 预设的「主体 BC1、带 alpha 用 BC7」。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DdsFormat {
    Auto,
    Bc1,
    Bc7,
}

impl DdsFormat {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "auto" => Some(Self::Auto),
            "bc1" => Some(Self::Bc1),
            "bc7" => Some(Self::Bc7),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Bc1 => "bc1",
            Self::Bc7 => "bc7",
        }
    }
}

/// 目标 `.dds` 已存在时的处理策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverwritePolicy {
    Skip,
    Overwrite,
    Rename,
}

impl OverwritePolicy {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "skip" => Some(Self::Skip),
            "overwrite" => Some(Self::Overwrite),
            "rename" => Some(Self::Rename),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Skip => "skip",
            Self::Overwrite => "overwrite",
            Self::Rename => "rename",
        }
    }
}

/// 编码后端（ADR 0023 P1）：默认沿用外部 TODDS，可显式选择内置纯 Rust 编码器。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextureBackend {
    Todds,
    Rust,
}

impl TextureBackend {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "todds" => Some(Self::Todds),
            "rust" => Some(Self::Rust),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Todds => "todds",
            Self::Rust => "rust",
        }
    }
}

/// 允许的最大边长档位（ADR 0041 D1）。
pub const TEXTURE_MAX_EDGES: [u16; 3] = [2048, 1024, 512];

/// 校验并解析最大边长档位：只接受 2048 / 1024 / 512。
pub fn parse_texture_max_edge(value: u64) -> Option<u16> {
    u16::try_from(value)
        .ok()
        .filter(|edge| TEXTURE_MAX_EDGES.contains(edge))
}

/// 单次转换选项（来自请求体，不落设置）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureConvertOptions {
    pub backend: TextureBackend,
    pub format: DdsFormat,
    pub mipmaps: bool,
    pub fix_size: bool,
    pub overwrite: OverwritePolicy,
    /// Rust 后端的最大边长（ADR 0041 D1）；`None` 表示不缩放，TODDS 后端必须为 `None`。
    pub max_edge: Option<u16>,
}

impl Default for TextureConvertOptions {
    fn default() -> Self {
        Self {
            backend: TextureBackend::Todds,
            format: DdsFormat::Auto,
            mipmaps: true,
            fix_size: true,
            overwrite: OverwritePolicy::Skip,
            max_edge: None,
        }
    }
}

/// 一个待转换的 PNG 及其落盘目标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureJob {
    /// 模组 `path_hash`（任务明细里的 `id`）。
    pub id: String,
    /// 模组内相对路径（`/` 分隔，不含真实绝对路径）。
    pub file: String,
    pub source: PathBuf,
    pub target: PathBuf,
}

/// 规划阶段被跳过的 PNG（原因码供任务明细与前端展示）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureSkip {
    pub id: String,
    pub file: String,
    pub reason: &'static str,
}

/// 一个模组的规划结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModTexturePlan {
    pub files: Vec<TextureJob>,
    pub skipped: Vec<TextureSkip>,
}

/// 扫描模组根目录下 `Textures/`（大小写不敏感）内的 PNG，并按覆盖策略生成计划。
///
/// 规则：
/// - 只处理 `<mod_root>/Textures/` 内的 PNG；`About/Preview.png` 与根目录其他 PNG 不参与；
/// - 不跟随符号链接（目录与文件都跳过，原因 `not_allowed`）；
/// - 目标为同名 `.dds`（与 PNG 同目录）；
/// - `skip` 遇到已存在目标跳过 `exists`；`overwrite` 覆盖；`rename` 依次尝试
///   `stem_1.dds`、`stem_2.dds`……；目标路径本身是符号链接或目录时跳过 `not_allowed`。
pub fn plan_mod_textures(
    mod_id: &str,
    mod_root: &Path,
    options: &TextureConvertOptions,
) -> ModTexturePlan {
    let mut plan = ModTexturePlan::default();
    let Some(textures_dir) = find_textures_dir(mod_root) else {
        return plan;
    };

    let mut pngs = Vec::new();
    collect_pngs(&textures_dir, &mut pngs);
    pngs.sort();

    for source in pngs {
        let Ok(relative) = source.strip_prefix(mod_root) else {
            continue;
        };
        let file = relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        let Ok(meta) = fs::symlink_metadata(&source) else {
            plan.skipped.push(TextureSkip {
                id: mod_id.to_string(),
                file,
                reason: "not_allowed",
            });
            continue;
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            plan.skipped.push(TextureSkip {
                id: mod_id.to_string(),
                file,
                reason: "not_allowed",
            });
            continue;
        }

        let base_target = source.with_extension("dds");
        let target = match resolve_target(&base_target, options.overwrite) {
            TargetOutcome::Use(path) => path,
            TargetOutcome::Skip(reason) => {
                plan.skipped.push(TextureSkip {
                    id: mod_id.to_string(),
                    file,
                    reason,
                });
                continue;
            }
        };
        plan.files.push(TextureJob {
            id: mod_id.to_string(),
            file,
            source,
            target,
        });
    }

    plan
}

enum TargetOutcome {
    Use(PathBuf),
    Skip(&'static str),
}

/// 官方内容：`ModType::Ludeon` 或 `packageId` 以 `ludeon.rimworld` 开头（ADR 0025 D3）。
pub fn is_official_mod(item: &ListedMod) -> bool {
    item.mod_type == ModType::Ludeon
        || item
            .package_id()
            .is_some_and(|id| id.key().starts_with("ludeon.rimworld"))
}

/// 模组 `Textures/`（大小写不敏感）内是否至少有一个真实 PNG 文件（不跟随符号链接）。
pub fn mod_has_png_textures(mod_root: &Path) -> bool {
    let Some(textures_dir) = find_textures_dir(mod_root) else {
        return false;
    };
    let mut pngs = Vec::new();
    collect_pngs(&textures_dir, &mut pngs);
    !pngs.is_empty()
}

fn resolve_target(base: &Path, policy: OverwritePolicy) -> TargetOutcome {
    match fs::symlink_metadata(base) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || meta.file_type().is_dir() {
                return TargetOutcome::Skip("not_allowed");
            }
            match policy {
                OverwritePolicy::Skip => TargetOutcome::Skip("exists"),
                OverwritePolicy::Overwrite => TargetOutcome::Use(base.to_path_buf()),
                OverwritePolicy::Rename => TargetOutcome::Use(unique_sibling(base)),
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            TargetOutcome::Use(base.to_path_buf())
        }
        Err(_) => TargetOutcome::Skip("not_allowed"),
    }
}

/// 在同目录找一个不存在的 `stem_N.dds`。
fn unique_sibling(base: &Path) -> PathBuf {
    let parent = base.parent().unwrap_or_else(|| Path::new(""));
    let stem = base
        .file_stem()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = base
        .extension()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "dds".to_string());
    for index in 1..=1000 {
        let candidate = parent.join(format!("{stem}_{index}.{extension}"));
        if fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }
    parent.join(format!("{stem}_new.{extension}"))
}

fn find_textures_dir(mod_root: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(mod_root).ok()?;
    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() || !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name();
        if name.to_string_lossy().eq_ignore_ascii_case("textures") {
            candidates.push(entry.path());
        }
    }
    candidates.sort();
    candidates.into_iter().next()
}

fn collect_pngs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            collect_pngs(&path, out);
        } else if file_type.is_file() && is_png(&path) {
            out.push(path);
        }
    }
}

fn is_png(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.to_string_lossy().eq_ignore_ascii_case("png"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_root(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "riman-core-textures-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("创建临时目录");
        root
    }

    fn write_png(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("创建目录");
        }
        fs::write(path, b"png").expect("写 PNG");
    }

    #[test]
    fn parses_formats_and_policies() {
        assert_eq!(DdsFormat::parse("auto"), Some(DdsFormat::Auto));
        assert_eq!(DdsFormat::parse("bc1"), Some(DdsFormat::Bc1));
        assert_eq!(DdsFormat::parse("bc7"), Some(DdsFormat::Bc7));
        assert_eq!(DdsFormat::parse("bc3"), None);
        assert_eq!(OverwritePolicy::parse("skip"), Some(OverwritePolicy::Skip));
        assert_eq!(
            OverwritePolicy::parse("overwrite"),
            Some(OverwritePolicy::Overwrite)
        );
        assert_eq!(
            OverwritePolicy::parse("rename"),
            Some(OverwritePolicy::Rename)
        );
        assert_eq!(OverwritePolicy::parse("replace"), None);
        assert_eq!(DdsFormat::Auto.as_str(), "auto");
        assert_eq!(OverwritePolicy::Skip.as_str(), "skip");
        assert_eq!(TextureBackend::parse("todds"), Some(TextureBackend::Todds));
        assert_eq!(TextureBackend::parse("rust"), Some(TextureBackend::Rust));
        assert_eq!(TextureBackend::parse("auto"), None);
        assert_eq!(TextureBackend::Todds.as_str(), "todds");
        assert_eq!(TextureBackend::Rust.as_str(), "rust");
        assert_eq!(
            TextureConvertOptions::default().backend,
            TextureBackend::Todds
        );
    }

    #[test]
    fn plans_only_pngs_under_textures_and_skips_about_preview() {
        let root = temp_root("plan");
        write_png(&root.join("Textures").join("Things").join("Wall.PNG"));
        write_png(&root.join("Textures").join("icon.png"));
        write_png(&root.join("About").join("Preview.png"));
        write_png(&root.join("Docs").join("shot.png"));
        fs::write(root.join("Textures").join("readme.txt"), b"x").expect("写文本");

        let plan = plan_mod_textures("hash1", &root, &TextureConvertOptions::default());
        assert_eq!(plan.skipped, Vec::new());
        let files: Vec<&str> = plan.files.iter().map(|job| job.file.as_str()).collect();
        assert_eq!(files, vec!["Textures/Things/Wall.PNG", "Textures/icon.png"]);
        assert_eq!(plan.files[0].id, "hash1");
        assert_eq!(
            plan.files[0].target,
            root.join("Textures").join("Things").join("Wall.dds")
        );

        fs::remove_dir_all(&root).expect("清理");
    }

    #[test]
    fn missing_textures_dir_is_empty_plan() {
        let root = temp_root("missing");
        write_png(&root.join("About").join("Preview.png"));
        let plan = plan_mod_textures("hash1", &root, &TextureConvertOptions::default());
        assert!(plan.files.is_empty());
        assert!(plan.skipped.is_empty());
        fs::remove_dir_all(&root).expect("清理");
    }

    #[test]
    fn honours_overwrite_policies() {
        let root = temp_root("overwrite");
        write_png(&root.join("Textures").join("a.png"));
        let existing = root.join("Textures").join("a.dds");
        fs::write(&existing, b"old").expect("写旧 DDS");

        let skip = plan_mod_textures(
            "m",
            &root,
            &TextureConvertOptions {
                overwrite: OverwritePolicy::Skip,
                ..TextureConvertOptions::default()
            },
        );
        assert!(skip.files.is_empty());
        assert_eq!(skip.skipped[0].reason, "exists");

        let overwrite = plan_mod_textures(
            "m",
            &root,
            &TextureConvertOptions {
                overwrite: OverwritePolicy::Overwrite,
                ..TextureConvertOptions::default()
            },
        );
        assert_eq!(overwrite.files.len(), 1);
        assert_eq!(overwrite.files[0].target, existing);

        fs::write(root.join("Textures").join("a_1.dds"), b"old").expect("写旧 DDS 2");
        let rename = plan_mod_textures(
            "m",
            &root,
            &TextureConvertOptions {
                overwrite: OverwritePolicy::Rename,
                ..TextureConvertOptions::default()
            },
        );
        assert_eq!(rename.files.len(), 1);
        assert_eq!(
            rename.files[0].target,
            root.join("Textures").join("a_2.dds")
        );

        fs::remove_dir_all(&root).expect("清理");
    }

    #[cfg(unix)]
    #[test]
    fn skips_symlinked_directories_and_files() {
        use std::os::unix::fs::symlink;

        let root = temp_root("symlink");
        write_png(&root.join("Textures").join("real.png"));
        let outside = root.join("Outside");
        write_png(&outside.join("secret.png"));
        symlink(&outside, root.join("Textures").join("linked_dir")).expect("建目录链接");
        symlink(
            outside.join("secret.png"),
            root.join("Textures").join("linked.png"),
        )
        .expect("建文件链接");

        let plan = plan_mod_textures("m", &root, &TextureConvertOptions::default());
        let files: Vec<&str> = plan.files.iter().map(|job| job.file.as_str()).collect();
        assert_eq!(files, vec!["Textures/real.png"]);

        fs::remove_dir_all(&root).expect("清理");
    }

    #[test]
    fn max_edge_accepts_only_supported_tiers() {
        assert_eq!(TEXTURE_MAX_EDGES, [2048, 1024, 512]);
        assert_eq!(parse_texture_max_edge(2048), Some(2048));
        assert_eq!(parse_texture_max_edge(1024), Some(1024));
        assert_eq!(parse_texture_max_edge(512), Some(512));
        assert_eq!(parse_texture_max_edge(4096), None);
        assert_eq!(parse_texture_max_edge(0), None);
        assert_eq!(parse_texture_max_edge(u64::MAX), None);
    }
}

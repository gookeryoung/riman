//! RimWorld 路径自动探测（移植 Python `app/services/path_autodetect_service.py`）。
//!
//! 口径与 Python 版一致：
//!
//! 1. 先找 Steam 安装根：Windows 读注册表（`HKLM\...\Valve\Steam\InstallPath`，要求 `steam.exe` 存在）
//!    再回落默认目录；Linux 按发行版 / Flatpak / Snap 的常见目录依次尝试；macOS 只有
//!    `~/Library/Application Support/Steam`。候选根必须含 `steamapps/` 或 `config/libraryfolders.vdf`。
//! 2. 读 `<Steam>/config/libraryfolders.vdf`（其次 `steamapps/libraryfolders.vdf`），找 `apps` 里
//!    有 `294100`（RimWorld）的库；找不到就回落 `<Steam>/steamapps/common/RimWorld`。
//! 3. 创意工坊目录从游戏目录所在的库推出：`<库>/steamapps/workshop/content/294100`。
//! 4. 配置目录按平台给（Windows `%USERPROFILE%\AppData\LocalLow\...\Config`；Linux 优先 Steam
//!    Proton 前缀、否则原生 unity3d 目录；macOS `~/Library/Application Support/Rimworld/Config`）。
//!
//! 探测结果只是**候选**：调用方还要检查各目录是否存在，只往空字段里填（Python 的界面行为）。

use std::path::{Path, PathBuf};

/// 探测到的候选路径。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedPaths {
    pub steam_root: Option<PathBuf>,
    pub game_folder: PathBuf,
    pub config_folder: PathBuf,
    /// 本地模组目录：`<game_folder>/Mods`（Python 版同样由 game_folder 拼出）。
    pub local_folder: PathBuf,
    pub workshop_folder: PathBuf,
}

/// 按当前平台探测候选路径；不支持的平台返回 `None`。
pub fn detect() -> Option<DetectedPaths> {
    let home = home_dir()?;
    #[cfg(windows)]
    {
        Some(detect_windows(&home))
    }
    #[cfg(target_os = "macos")]
    {
        Some(detect_macos(&home))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Some(detect_linux(&home))
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = home;
        None
    }
}

fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let key = "USERPROFILE";
    #[cfg(not(windows))]
    let key = "HOME";
    std::env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Steam 安装根候选是否有效：目录存在且含 `steamapps/` 或 `config/libraryfolders.vdf`。
fn is_steam_root(candidate: &Path) -> bool {
    candidate.is_dir()
        && (candidate.join("steamapps").is_dir()
            || candidate
                .join("config")
                .join("libraryfolders.vdf")
                .is_file())
}

fn first_steam_root(candidates: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    candidates
        .into_iter()
        .find(|candidate| is_steam_root(candidate))
}

/// 在 Steam 根的 `libraryfolders.vdf` 里找 RimWorld 所在库；返回 `<库>/steamapps/common/RimWorld`。
fn rimworld_in_steam_root(steam_root: &Path) -> Option<PathBuf> {
    let primary = steam_root.join("config").join("libraryfolders.vdf");
    let backup = steam_root.join("steamapps").join("libraryfolders.vdf");
    let vdf_path = if primary.is_file() {
        primary
    } else if backup.is_file() {
        backup
    } else {
        return None;
    };
    let text = std::fs::read_to_string(&vdf_path).ok()?;
    let library = find_rimworld_library(&text)?;
    Some(
        PathBuf::from(library)
            .join("steamapps")
            .join("common")
            .join("RimWorld"),
    )
}

fn game_folder_for(steam_root: Option<&Path>, fallback_root: &Path) -> PathBuf {
    match steam_root {
        Some(root) => rimworld_in_steam_root(root)
            .unwrap_or_else(|| root.join("steamapps").join("common").join("RimWorld")),
        None => fallback_root
            .join("steamapps")
            .join("common")
            .join("RimWorld"),
    }
}

/// 游戏目录所在的 `steamapps` 目录：向上找名为 `common` 的祖先，取它的父目录。
fn steamapps_dir_of(game_folder: &Path) -> Option<PathBuf> {
    game_folder.ancestors().find_map(|ancestor| {
        ancestor
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("common"))
            .then(|| ancestor.parent().map(Path::to_path_buf))
            .flatten()
    })
}

fn workshop_folder_for(
    game_folder: &Path,
    steam_root: Option<&Path>,
    fallback_root: &Path,
) -> PathBuf {
    match steamapps_dir_of(game_folder) {
        Some(steamapps) => steamapps.join("workshop").join("content").join("294100"),
        None => steam_root
            .unwrap_or(fallback_root)
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join("294100"),
    }
}

// ---- Windows ----

/// `reg query ... /v <name>` 的输出行：
/// `    InstallPath    REG_SZ    D:\Games\Steam`。认 `REG_SZ` / `REG_EXPAND_SZ`，值里可以有空格。
#[cfg(any(windows, test))]
fn parse_reg_value<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let trimmed = line.trim_start();
    let rest = trimmed.strip_prefix(name)?;
    let rest = rest.trim_start();
    let (kind, value) = rest.split_once(char::is_whitespace)?;
    if kind != "REG_SZ" && kind != "REG_EXPAND_SZ" {
        return None;
    }
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

/// 展开 `%VAR%`（`REG_EXPAND_SZ` 的写法）；未定义的变量原样保留。
#[cfg(windows)]
fn expand_env_vars(value: &str) -> String {
    let mut expanded = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find('%') {
        expanded.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let name = &after[..end];
            match std::env::var(name) {
                Ok(replacement) if !name.is_empty() => expanded.push_str(&replacement),
                _ => {
                    expanded.push('%');
                    expanded.push_str(name);
                    expanded.push('%');
                }
            }
            rest = &after[end + 1..];
        } else {
            expanded.push_str(&rest[start..]);
            rest = "";
        }
    }
    expanded.push_str(rest);
    expanded
}

#[cfg(windows)]
fn steam_roots_from_registry() -> Vec<PathBuf> {
    // HKLM 是 Steam 标准安装的 InstallPath；HKCU 的 SteamPath 兜底覆盖未写 HKLM 的安装。
    const QUERIES: [(&str, &str); 3] = [
        (r"HKLM\SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"),
        (r"HKLM\SOFTWARE\Valve\Steam", "InstallPath"),
        (r"HKCU\Software\Valve\Steam", "SteamPath"),
    ];
    let mut roots = Vec::new();
    for (key, value_name) in QUERIES {
        let Ok(output) = std::process::Command::new("reg")
            .args(["query", key, "/v", value_name])
            .output()
        else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            if let Some(value) = parse_reg_value(line, value_name) {
                let root = PathBuf::from(expand_env_vars(value));
                // 与 Python 版一致：注册表指向的目录必须真有 steam.exe，否则当没找到。
                if root.join("steam.exe").is_file() && !roots.contains(&root) {
                    roots.push(root);
                }
            }
        }
    }
    roots
}

#[cfg(windows)]
fn detect_windows(home: &Path) -> DetectedPaths {
    let mut candidates = steam_roots_from_registry();
    candidates.push(PathBuf::from(r"C:\Program Files (x86)\Steam"));
    candidates.push(PathBuf::from(r"C:\Program Files\Steam"));
    let steam_root = first_steam_root(candidates);

    let fallback_root = PathBuf::from(r"C:\Program Files (x86)\Steam");
    let game_folder = game_folder_for(steam_root.as_deref(), &fallback_root);
    let workshop_folder = workshop_folder_for(&game_folder, steam_root.as_deref(), &fallback_root);
    let config_folder = home
        .join("AppData")
        .join("LocalLow")
        .join("Ludeon Studios")
        .join("RimWorld by Ludeon Studios")
        .join("Config");
    DetectedPaths {
        steam_root,
        local_folder: game_folder.join("Mods"),
        game_folder,
        config_folder,
        workshop_folder,
    }
}

// ---- Linux ----

#[cfg(all(unix, not(target_os = "macos")))]
fn detect_linux(home: &Path) -> DetectedPaths {
    let candidates = [
        home.join(".steam").join("debian-installation"),
        home.join(".steam").join("steam"),
        home.join(".local").join("share").join("Steam"),
        home.join(".var")
            .join("app")
            .join("com.valvesoftware.Steam")
            .join(".local")
            .join("share")
            .join("Steam"),
        home.join("snap")
            .join("steam")
            .join("common")
            .join(".local")
            .join("share")
            .join("Steam"),
    ];
    let steam_root = first_steam_root(candidates);

    let fallback_root = home.join(".steam").join("steam");
    let game_folder = game_folder_for(steam_root.as_deref(), &fallback_root);
    let workshop_folder = workshop_folder_for(&game_folder, steam_root.as_deref(), &fallback_root);

    let native_config = home
        .join(".config")
        .join("unity3d")
        .join("Ludeon Studios")
        .join("RimWorld by Ludeon Studios")
        .join("Config");
    let proton_config = steam_root.as_ref().map(|root| {
        root.join("steamapps")
            .join("compatdata")
            .join("294100")
            .join("pfx")
            .join("drive_c")
            .join("users")
            .join("steamuser")
            .join("AppData")
            .join("LocalLow")
            .join("Ludeon Studios")
            .join("RimWorld by Ludeon Studios")
            .join("Config")
    });
    let config_folder = match proton_config {
        Some(proton) if proton.is_dir() => proton,
        _ => native_config,
    };

    DetectedPaths {
        steam_root,
        local_folder: game_folder.join("Mods"),
        game_folder,
        config_folder,
        workshop_folder,
    }
}

// ---- macOS ----

#[cfg(target_os = "macos")]
fn detect_macos(home: &Path) -> DetectedPaths {
    let steam_base = home
        .join("Library")
        .join("Application Support")
        .join("Steam");
    let steam_root = first_steam_root([steam_base.clone()]);

    let game_dir = game_folder_for(steam_root.as_deref(), &steam_base);
    let game_folder = find_mac_app_bundle(&game_dir);
    let workshop_folder = workshop_folder_for(&game_folder, steam_root.as_deref(), &steam_base);
    let config_folder = home
        .join("Library")
        .join("Application Support")
        .join("Rimworld")
        .join("Config");
    DetectedPaths {
        steam_root,
        local_folder: game_folder.join("Mods"),
        game_folder,
        config_folder,
        workshop_folder,
    }
}

/// RimWorld 目录下的 `.app` 包：目录存在且里面有 `*.app` 时取第一个，否则回落 `RimWorldMac.app`。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn find_mac_app_bundle(dir: &Path) -> PathBuf {
    if dir.is_dir()
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        let mut bundles: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_dir()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
            })
            .collect();
        bundles.sort();
        if let Some(bundle) = bundles.into_iter().next() {
            return bundle;
        }
    }
    dir.join("RimWorldMac.app")
}

// ---- VDF 解析（只取 libraryfolders.vdf 需要的最小结构）----

#[derive(Debug, Clone, PartialEq, Eq)]
enum VdfValue {
    Str(String),
    Map(Vec<(String, VdfValue)>),
}

impl VdfValue {
    fn get(&self, key: &str) -> Option<&VdfValue> {
        let Self::Map(entries) = self else {
            return None;
        };
        // VDF 的键按惯例不区分大小写。
        entries
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| value)
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(value) => Some(value),
            Self::Map(_) => None,
        }
    }

    fn as_map(&self) -> Option<&[(String, VdfValue)]> {
        match self {
            Self::Map(entries) => Some(entries),
            Self::Str(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Open,
    Close,
    Str(String),
}

fn tokenize_vdf(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                let mut value = String::new();
                while let Some(next) = chars.next() {
                    match next {
                        '\\' => match chars.peek() {
                            Some('"') | Some('\\') => {
                                if let Some(escaped) = chars.next() {
                                    value.push(escaped);
                                }
                            }
                            _ => value.push('\\'),
                        },
                        '"' => break,
                        other => value.push(other),
                    }
                }
                tokens.push(Token::Str(value));
            }
            '{' => tokens.push(Token::Open),
            '}' => tokens.push(Token::Close),
            _ => {}
        }
    }
    tokens
}

fn parse_vdf_map(tokens: &[Token], cursor: &mut usize, nested: bool) -> VdfValue {
    let mut entries: Vec<(String, VdfValue)> = Vec::new();
    while *cursor < tokens.len() {
        match &tokens[*cursor] {
            Token::Close => {
                *cursor += 1;
                if nested {
                    break;
                }
            }
            Token::Open => {
                // 没有键的裸块：跳过。
                *cursor += 1;
                let _ = parse_vdf_map(tokens, cursor, true);
            }
            Token::Str(key) => {
                let key = key.clone();
                *cursor += 1;
                match tokens.get(*cursor) {
                    Some(Token::Open) => {
                        *cursor += 1;
                        let map = parse_vdf_map(tokens, cursor, true);
                        entries.push((key, map));
                    }
                    Some(Token::Str(value)) => {
                        entries.push((key, VdfValue::Str(value.clone())));
                        *cursor += 1;
                    }
                    Some(Token::Close) => {
                        entries.push((key, VdfValue::Str(String::new())));
                    }
                    None => break,
                }
            }
        }
    }
    VdfValue::Map(entries)
}

/// 解析 `libraryfolders.vdf` 文本，返回拥有 app `294100` 的库路径（按文件顺序取第一个）。
pub fn find_rimworld_library(text: &str) -> Option<String> {
    const RIMWORLD_APP_ID: &str = "294100";
    let tokens = tokenize_vdf(text);
    let mut cursor = 0;
    let root = parse_vdf_map(&tokens, &mut cursor, false);
    let libraries = root.get("libraryfolders")?;
    for (_, library) in libraries.as_map()? {
        let has_rimworld = library
            .get("apps")
            .and_then(VdfValue::as_map)
            .is_some_and(|apps| apps.iter().any(|(app, _)| app == RIMWORLD_APP_ID));
        if has_rimworld
            && let Some(path) = library.get("path").and_then(VdfValue::as_str)
            && !path.trim().is_empty()
        {
            return Some(path.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const VDF: &str = r#"
"libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"label"		""
		"apps"
		{
			"228980"		"123"
			"294100"		"456789"
		}
	}
	"1"
	{
		"path"		"E:\\SteamLibrary"
		"label"		""
		"apps"
		{
			"111111"		"1"
		}
	}
}
"#;

    #[test]
    fn finds_library_that_owns_rimworld() {
        assert_eq!(
            find_rimworld_library(VDF).as_deref(),
            Some(r"C:\Program Files (x86)\Steam")
        );
    }

    #[test]
    fn picks_the_non_default_library_when_it_owns_rimworld() {
        let vdf = r#"
"libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"apps" { "228980" "1" }
	}
	"1"
	{
		"path"		"E:\\SteamLibrary"
		"apps" { "294100" "1" }
	}
}
"#;
        assert_eq!(
            find_rimworld_library(vdf).as_deref(),
            Some(r"E:\SteamLibrary")
        );
    }

    #[test]
    fn missing_or_broken_vdf_yields_none() {
        assert_eq!(find_rimworld_library(""), None);
        assert_eq!(find_rimworld_library("not a vdf at all"), None);
        assert_eq!(
            find_rimworld_library(
                "\"libraryfolders\" { \"0\" { \"path\" \"C:\\\\S\" \"apps\" { \"1\" \"1\" } } }"
            ),
            None
        );
    }

    #[test]
    fn workshop_follows_the_game_library() {
        let library = Path::new("SteamLibrary");
        let game = library.join("steamapps").join("common").join("RimWorld");
        let steam_root = Path::new("Steam");
        let workshop = workshop_folder_for(&game, Some(steam_root), steam_root);
        assert_eq!(
            workshop,
            library
                .join("steamapps")
                .join("workshop")
                .join("content")
                .join("294100")
        );
    }

    #[test]
    fn workshop_falls_back_to_steam_root_when_game_path_is_unusual() {
        let game = Path::new("Custom").join("RimWorld");
        let steam_root = Path::new("Steam");
        let workshop = workshop_folder_for(&game, Some(steam_root), steam_root);
        assert_eq!(
            workshop,
            steam_root
                .join("steamapps")
                .join("workshop")
                .join("content")
                .join("294100")
        );
    }

    #[test]
    fn steamapps_dir_is_found_case_insensitively() {
        let steamapps = Path::new("SteamLibrary").join("steamapps");
        let game = steamapps.join("Common").join("RimWorld");
        assert_eq!(steamapps_dir_of(&game), Some(steamapps));
    }

    #[test]
    fn parses_reg_query_output_line() {
        assert_eq!(
            parse_reg_value(
                "    InstallPath    REG_SZ    D:\\Games\\Steam",
                "InstallPath"
            ),
            Some(r"D:\Games\Steam")
        );
        assert_eq!(
            parse_reg_value(
                "    InstallPath    REG_SZ    C:\\Program Files (x86)\\Steam",
                "InstallPath"
            ),
            Some(r"C:\Program Files (x86)\Steam")
        );
        assert_eq!(
            parse_reg_value(
                "    InstallPath    REG_EXPAND_SZ    %ProgramFiles(x86)%\\Steam",
                "InstallPath"
            ),
            Some(r"%ProgramFiles(x86)%\Steam")
        );
        assert_eq!(
            parse_reg_value("    SteamPath    REG_SZ    d:/games/steam", "SteamPath"),
            Some("d:/games/steam")
        );
        assert_eq!(
            parse_reg_value("    SteamPath    REG_SZ    d:/games/steam", "InstallPath"),
            None
        );
        assert_eq!(
            parse_reg_value("    Other    REG_SZ    x", "InstallPath"),
            None
        );
        assert_eq!(
            parse_reg_value("    InstallPath    REG_DWORD    0x1", "InstallPath"),
            None
        );
        assert_eq!(
            parse_reg_value("    InstallPath    REG_SZ    ", "InstallPath"),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn expands_env_vars_keeping_unknown_placeholders() {
        assert_eq!(expand_env_vars(r"D:\Games\Steam"), r"D:\Games\Steam");
        assert_eq!(
            expand_env_vars(r"%SystemDrive%\Steam"),
            format!(
                r"{}\Steam",
                std::env::var("SystemDrive").unwrap_or_default()
            )
        );
        assert_eq!(
            expand_env_vars(r"%RIMSORT_NO_SUCH_VAR%\Steam"),
            r"%RIMSORT_NO_SUCH_VAR%\Steam"
        );
        assert_eq!(expand_env_vars(r"100% Steam"), r"100% Steam");
    }
}

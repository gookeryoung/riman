//! 活动模组纹理显存估算（ADR 0041 D3）。
//!
//! 只解析 PNG IHDR / DDS 头读取宽高与格式 bpp，不整图解码、不联网、不写盘。
//! 估算公式固定为 `ceil(width * height * bpp * 1.33 / 8)`，是粗略估算而非
//! 显存承诺；未知 / 损坏 / 非 2D 纹理计入 `skipped_count`。

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const PNG_BPP: u32 = 32;

/// 单个模组的显存估算结果（不含绝对路径）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModTextureEstimate {
    pub bytes: u64,
    pub texture_count: u64,
    pub skipped_count: u64,
}

/// `GET /api/textures/estimate` 响应里的单个模组项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextureEstimateItem {
    pub id: String,
    pub name: String,
    pub bytes: u64,
    pub texture_count: u64,
}

/// `GET /api/textures/estimate` 响应。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextureEstimateResponse {
    pub total_bytes: u64,
    pub texture_count: u64,
    pub skipped_count: u64,
    pub items: Vec<TextureEstimateItem>,
}

/// 单张贴图估算字节数：`ceil(width * height * bpp * 1.33 / 8)`。
///
/// 使用 `u128` 中间值并按 `u64::MAX` 饱和，避免异常 / 恶意头导致溢出 panic。
pub fn estimate_texture_bytes(width: u32, height: u32, bpp: u32) -> u64 {
    let product = u128::from(width) * u128::from(height) * u128::from(bpp);
    let bytes = (product * 133).div_ceil(800);
    u64::try_from(bytes).unwrap_or(u64::MAX)
}

/// 解析 PNG 签名与 IHDR，返回 `(width, height)`；非法 / 截断返回 `None`。
pub fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24
        || &bytes[..8] != b"\x89PNG\r\n\x1a\n"
        || &bytes[12..16] != b"IHDR"
        || u32::from_be_bytes(bytes[8..12].try_into().ok()?) != 13
    {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    if width == 0 || height == 0 {
        return None;
    }
    Some((width, height))
}

/// 解析 DDS 头（128 字节；DX10 再读 20 字节扩展头），返回 `(width, height, bpp)`。
///
/// 跳过 `depth > 1`、cubemap 与未知 / 不支持的格式。
pub fn dds_header_info(bytes: &[u8]) -> Option<(u32, u32, u32)> {
    if bytes.len() < 128 || &bytes[..4] != b"DDS " {
        return None;
    }
    let header_size = le_u32(bytes, 4)?;
    if header_size != 124 {
        return None;
    }
    let height = le_u32(bytes, 12)?;
    let width = le_u32(bytes, 16)?;
    let depth = le_u32(bytes, 24)?;
    if width == 0 || height == 0 || depth > 1 {
        return None;
    }
    let caps2 = le_u32(bytes, 112)?;
    if caps2 & 0x0000_FE00 != 0 {
        return None;
    }
    let pixel_flags = le_u32(bytes, 80)?;
    if pixel_flags & 0x4 != 0 {
        let fourcc = &bytes[84..88];
        if fourcc == b"DX10" {
            if bytes.len() < 148 {
                return None;
            }
            let dxgi = le_u32(bytes, 128)?;
            let resource_dimension = le_u32(bytes, 132)?;
            if resource_dimension != 3 {
                return None;
            }
            let bpp = dxgi_bpp(dxgi)?;
            return Some((width, height, bpp));
        }
        let bpp = legacy_fourcc_bpp(fourcc)?;
        return Some((width, height, bpp));
    }
    if pixel_flags & (0x40 | 0x20000) != 0 {
        let bit_count = le_u32(bytes, 88)?;
        if matches!(bit_count, 8 | 16 | 24 | 32) {
            return Some((width, height, bit_count));
        }
    }
    None
}

fn le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn legacy_fourcc_bpp(fourcc: &[u8]) -> Option<u32> {
    match fourcc {
        b"DXT1" => Some(4),
        b"DXT2" | b"DXT3" | b"DXT4" | b"DXT5" => Some(8),
        b"ATI1" | b"BC4U" | b"BC4S" => Some(4),
        b"ATI2" | b"BC5U" | b"BC5S" => Some(8),
        _ => None,
    }
}

fn dxgi_bpp(format: u32) -> Option<u32> {
    match format {
        2..=4 => Some(128),    // R32G32B32A32
        6..=8 => Some(96),     // R32G32B32
        10..=14 => Some(64),   // R16G16B16A16
        24..=26 => Some(32),   // R10G10B10A2 / R11G11B10F
        28..=32 => Some(32),   // R8G8B8A8
        34..=38 => Some(32),   // R16G16
        41..=43 => Some(32),   // R32
        49..=52 => Some(16),   // R8G8
        54..=59 => Some(16),   // R16 / D16
        61..=65 => Some(8),    // R8 / A8
        70..=72 => Some(4),    // BC1
        73..=78 => Some(8),    // BC2 / BC3
        79..=81 => Some(4),    // BC4
        82..=84 => Some(8),    // BC5
        85..=86 => Some(16),   // B5G6R5 / B5G5R5A1
        87..=93 => Some(32),   // B8G8R8A8 / B8G8R8X8 / R10G10B10_XR
        94..=99 => Some(8),    // BC6H / BC7
        100..=101 => Some(32), // AYUV / Y410
        102 => Some(64),       // Y416
        115 => Some(16),       // B4G4R4A4
        _ => None,
    }
}

/// 读取文件前 148 字节（头部解析用，不读整图）。
fn read_header(path: &Path) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let mut buffer = vec![0u8; 148];
    let mut file = file.take(148);
    let mut total = 0usize;
    while total < buffer.len() {
        match file.read(&mut buffer[total..]) {
            Ok(0) => break,
            Ok(read) => total += read,
            Err(_) => return None,
        }
    }
    buffer.truncate(total);
    Some(buffer)
}

/// 只读 DDS 头取宽高（清单记录 TODDS 输出尺寸用），不改文件。
pub fn dds_file_dimensions(path: &Path) -> Option<(u32, u32)> {
    let bytes = read_header(path)?;
    let (width, height, _bpp) = dds_header_info(&bytes)?;
    Some((width, height))
}

fn texture_file_size(path: &Path, is_dds: bool) -> Option<u64> {
    let bytes = read_header(path)?;
    if is_dds {
        let (width, height, bpp) = dds_header_info(&bytes)?;
        Some(estimate_texture_bytes(width, height, bpp))
    } else {
        let (width, height) = png_dimensions(&bytes)?;
        Some(estimate_texture_bytes(width, height, PNG_BPP))
    }
}

/// 扫描单个模组 `<mod_root>/Textures/`（大小写不敏感，不跟随符号链接）内的
/// `.png` / `.dds` 估算显存；同目录同名 stem 优先 `.dds` 且不重复计数。
pub fn estimate_mod_textures(mod_root: &Path) -> ModTextureEstimate {
    let Some(textures_dir) = super::find_textures_dir(mod_root) else {
        return ModTextureEstimate::default();
    };
    let mut candidates: BTreeMap<(String, String), (PathBuf, bool)> = BTreeMap::new();
    collect_texture_candidates(&textures_dir, &textures_dir, &mut candidates);
    let mut result = ModTextureEstimate::default();
    for (_key, (path, is_dds)) in candidates {
        match texture_file_size(&path, is_dds) {
            Some(size) => {
                result.bytes = result.bytes.saturating_add(size);
                result.texture_count = result.texture_count.saturating_add(1);
            }
            None => result.skipped_count = result.skipped_count.saturating_add(1),
        }
    }
    result
}

fn collect_texture_candidates(
    base: &Path,
    dir: &Path,
    out: &mut BTreeMap<(String, String), (PathBuf, bool)>,
) {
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
            collect_texture_candidates(base, &path, out);
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|value| value.to_str()) else {
            continue;
        };
        let is_dds = ext.eq_ignore_ascii_case("dds");
        let is_png = ext.eq_ignore_ascii_case("png");
        if !is_dds && !is_png {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
            continue;
        };
        let parent = path.parent().unwrap_or(base);
        let rel_dir = parent
            .strip_prefix(base)
            .unwrap_or(Path::new(""))
            .components()
            .map(|part| part.as_os_str().to_string_lossy().to_ascii_lowercase())
            .collect::<Vec<_>>()
            .join("/");
        let key = (rel_dir, stem.to_ascii_lowercase());
        match out.get(&key) {
            Some((_existing, true)) => {
                // 已有 DDS 优先，忽略 PNG。
            }
            Some((_existing, false)) if is_png => {
                // 已有 PNG，重复同名（不区分大小写）PNG 保留先遇到的一个。
            }
            _ => {
                out.insert(key, (path, is_dds));
            }
        }
    }
}

/// 把模组的估算结果汇总进响应列表（按字节降序、`id` 升序）。
pub fn build_estimate_response(
    items: Vec<(String, String, ModTextureEstimate)>,
) -> TextureEstimateResponse {
    let mut response = TextureEstimateResponse::default();
    for (id, name, estimate) in items {
        response.total_bytes = response.total_bytes.saturating_add(estimate.bytes);
        response.texture_count = response
            .texture_count
            .saturating_add(estimate.texture_count);
        response.skipped_count = response
            .skipped_count
            .saturating_add(estimate.skipped_count);
        if estimate.texture_count > 0 {
            response.items.push(TextureEstimateItem {
                id,
                name,
                bytes: estimate.bytes,
                texture_count: estimate.texture_count,
            });
        }
    }
    response.items.sort_by(|left, right| {
        right
            .bytes
            .cmp(&left.bytes)
            .then_with(|| left.id.cmp(&right.id))
    });
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "riman-texture-estimate-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn png_header(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
        bytes
    }

    fn dds_header(width: u32, height: u32, fourcc: &[u8; 4]) -> Vec<u8> {
        let mut bytes = vec![0u8; 128];
        bytes[..4].copy_from_slice(b"DDS ");
        bytes[4..8].copy_from_slice(&124u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&height.to_le_bytes());
        bytes[16..20].copy_from_slice(&width.to_le_bytes());
        bytes[76..80].copy_from_slice(&32u32.to_le_bytes());
        bytes[80..84].copy_from_slice(&0x4u32.to_le_bytes());
        bytes[84..88].copy_from_slice(fourcc);
        bytes
    }

    fn dds_dx10(width: u32, height: u32, dxgi: u32) -> Vec<u8> {
        let mut bytes = dds_header(width, height, b"DX10");
        bytes.extend_from_slice(&dxgi.to_le_bytes());
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes
    }

    #[test]
    fn formula_matches_ceiling_and_saturates() {
        assert_eq!(estimate_texture_bytes(1, 1, 32), 6); // ceil(32*1.33/8)=ceil(5.32)=6
        assert_eq!(estimate_texture_bytes(1024, 1024, 4), 697_304);
        assert_eq!(estimate_texture_bytes(0, 100, 32), 0);
        assert_eq!(
            estimate_texture_bytes(u32::MAX, u32::MAX, 128),
            u64::MAX,
            "极端值应饱和而不是溢出"
        );
    }

    #[test]
    fn parses_png_and_dds_headers() {
        assert_eq!(png_dimensions(&png_header(2048, 1024)), Some((2048, 1024)));
        assert_eq!(png_dimensions(b"short"), None);
        assert_eq!(png_dimensions(&png_header(0, 10)), None);

        assert_eq!(
            dds_header_info(&dds_header(512, 256, b"DXT1")),
            Some((512, 256, 4))
        );
        assert_eq!(
            dds_header_info(&dds_header(512, 256, b"DXT5")),
            Some((512, 256, 8))
        );
        assert_eq!(dds_header_info(&dds_header(8, 8, b"ATI1")), Some((8, 8, 4)));
        assert_eq!(
            dds_header_info(&dds_dx10(256, 128, 98)),
            Some((256, 128, 8)),
            "DXGI BC7_UNORM 应为 8bpp"
        );
        assert_eq!(
            dds_header_info(&dds_dx10(256, 128, 28)),
            Some((256, 128, 32)),
            "DXGI R8G8B8A8_UNORM 应为 32bpp"
        );
        assert_eq!(dds_header_info(&dds_header(8, 8, b"XXXX")), None);
    }

    #[test]
    fn rejects_cubemap_and_volume_textures() {
        let mut cube = dds_header(8, 8, b"DXT1");
        cube[112..116].copy_from_slice(&0x200u32.to_le_bytes());
        assert_eq!(dds_header_info(&cube), None);

        let mut volume = dds_header(8, 8, b"DXT1");
        volume[24..28].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(dds_header_info(&volume), None);
    }

    #[test]
    fn scans_textures_prefers_dds_and_counts_skips() {
        let root = temp_dir("scan");
        let textures = root.join("Textures");
        fs::create_dir_all(textures.join("Things")).expect("mkdir");
        fs::write(textures.join("a.png"), png_header(100, 50)).expect("png");
        fs::write(textures.join("a.dds"), dds_header(10, 10, b"DXT1")).expect("dds");
        fs::write(textures.join("Things").join("b.PNG"), png_header(20, 10)).expect("png");
        fs::write(textures.join("broken.dds"), b"DDS broken").expect("broken");
        fs::write(textures.join("note.txt"), b"ignore").expect("txt");

        let estimate = estimate_mod_textures(&root);
        // a.dds (10x10x4) + b.png (20x10x32)，同 stem a.png 被忽略，broken 计入跳过。
        let expected = estimate_texture_bytes(10, 10, 4) + estimate_texture_bytes(20, 10, 32);
        assert_eq!(estimate.bytes, expected);
        assert_eq!(estimate.texture_count, 2);
        assert_eq!(estimate.skipped_count, 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn response_filters_empty_mods_and_sorts_by_bytes_desc_then_id() {
        let response = build_estimate_response(vec![
            (
                "b".into(),
                "B".into(),
                ModTextureEstimate {
                    bytes: 10,
                    texture_count: 1,
                    skipped_count: 0,
                },
            ),
            (
                "a".into(),
                "A".into(),
                ModTextureEstimate {
                    bytes: 10,
                    texture_count: 1,
                    skipped_count: 2,
                },
            ),
            (
                "empty".into(),
                "Empty".into(),
                ModTextureEstimate {
                    bytes: 0,
                    texture_count: 0,
                    skipped_count: 3,
                },
            ),
            (
                "c".into(),
                "C".into(),
                ModTextureEstimate {
                    bytes: 20,
                    texture_count: 2,
                    skipped_count: 1,
                },
            ),
        ]);
        let ids: Vec<&str> = response.items.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(ids, vec!["c", "a", "b"]);
        assert_eq!(response.total_bytes, 40);
        assert_eq!(response.texture_count, 4);
        // 空模组不进 items，但其跳过数仍计入全局 skipped_count（0 + 2 + 3 + 1）。
        assert_eq!(response.skipped_count, 6);
    }
}

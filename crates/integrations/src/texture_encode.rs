//! 内置纯 Rust 纹理编码器（ADR 0023 P1）。
//!
//! 把单个 PNG 解码为 RGBA8，按 RimWorld / TODDS 口径做垂直翻转、尺寸补齐与
//! mipmap 生成，再用 `rusty_dds` 编成 DDS：`BC1` 写 legacy `DXT1` 头（与 TODDS
//! 一致），`BC7` 写 `DX10` 头。`Auto` 沿用「主体 BC1、含 alpha 用 BC7」口径
//! （alpha 判定发生在补齐之后，透明补齐像素同样触发 BC7，与 TODDS 一致）。
//!
//! 依赖口径：`rusty_dds` 关闭默认 features 只保留 `encode`（不含 `simd` 与
//! `decode`，crate 内 `forbid(unsafe_code)`，MSRV 1.73，MIT）；PNG 解码用 `png`
//! 0.18（MIT OR Apache-2.0，MSRV 1.73）。错误只返回固定文案，不携带路径（H12）。

use std::fs;
use std::io::Cursor;
use std::path::Path;

use riman_core::textures::DdsFormat;
use rusty_dds::{D3DFormat, Dds, DecodeContent, EncodeLayout, NewD3dParams};

/// 单张 PNG 的最大边长（防异常大图耗尽内存）。
const MAX_TEXTURE_SIDE: u32 = 16_384;
/// 单张 PNG 的最大像素数（4 字节 RGBA 约 256 MB 上限）。
const MAX_TEXTURE_PIXELS: u64 = 64 * 1024 * 1024;

/// 内置编码器选项（由 core 校验后的选项映射而来）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RustEncodeOptions {
    pub format: DdsFormat,
    pub mipmaps: bool,
    pub fix_size: bool,
    /// 最大边长（ADR 0041 D1 / D2）；`None` 表示保持原尺寸，只缩小不放大。
    pub max_edge: Option<u16>,
}

/// 编码结果摘要（`format` 是 `Auto` 解析后的实际格式）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodedDdsInfo {
    pub width: u32,
    pub height: u32,
    pub format: DdsFormat,
    pub mip_levels: u32,
}

/// 编码错误：固定文案、不含路径；`reason_code` 映射任务 `failed[].reason`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TextureEncodeError {
    #[error("读取 PNG 文件失败")]
    Read,
    #[error("PNG 解码失败")]
    Decode,
    #[error("纹理尺寸超出支持范围")]
    TooLarge,
    #[error("DDS 编码失败")]
    Encode,
    #[error("写入 DDS 文件失败")]
    Write,
}

impl TextureEncodeError {
    pub fn reason_code(self) -> &'static str {
        match self {
            Self::Read | Self::Write => "io_error",
            Self::Decode | Self::TooLarge | Self::Encode => "encode_failed",
        }
    }
}

/// 读取 `source` 并在 `destination` 写出 DDS（通常位于隔离暂存目录）。
/// 只读取源 PNG，不修改它；写入不是原子的，原子替换由调用方完成。
pub fn encode_png_to_dds(
    source: &Path,
    destination: &Path,
    options: &RustEncodeOptions,
) -> Result<EncodedDdsInfo, TextureEncodeError> {
    let bytes = fs::read(source).map_err(|_| TextureEncodeError::Read)?;
    let (dds_bytes, info) = encode_png_bytes_to_dds(&bytes, options)?;
    fs::write(destination, dds_bytes).map_err(|_| TextureEncodeError::Write)?;
    Ok(info)
}

/// 把内存中的 PNG 字节编码为 DDS 字节（便于单测与复用）。
pub fn encode_png_bytes_to_dds(
    png_bytes: &[u8],
    options: &RustEncodeOptions,
) -> Result<(Vec<u8>, EncodedDdsInfo), TextureEncodeError> {
    let (rgba, width, height) = decode_png_rgba8(png_bytes)?;
    let (scaled_width, scaled_height) = scaled_dimensions(width, height, options.max_edge);
    let (rgba, width, height) = if (scaled_width, scaled_height) == (width, height) {
        (rgba, width, height)
    } else {
        let resized = resize_rgba_area(&rgba, width, height, scaled_width, scaled_height);
        (resized, scaled_width, scaled_height)
    };
    let (out_width, out_height) = if options.fix_size {
        (next_multiple_of_four(width), next_multiple_of_four(height))
    } else {
        (width, height)
    };
    let flipped = flip_and_pad(&rgba, width, height, out_width, out_height);
    let resolved = resolve_format(options.format, &flipped);
    let mip_levels = if options.mipmaps {
        mip_levels(out_width, out_height)
    } else {
        1
    };
    let content = match resolved {
        DdsFormat::Bc1 => DecodeContent::Bc1,
        DdsFormat::Bc7 => DecodeContent::Bc7,
        DdsFormat::Auto => unreachable!("resolved format is always concrete"),
    };
    let layout = EncodeLayout::flat_2d(content, out_width, out_height).with_mips(mip_levels);
    let encoded =
        Dds::encode_from_rgba8(&flipped, layout).map_err(|_| TextureEncodeError::Encode)?;

    let dds = if resolved == DdsFormat::Bc1 {
        legacy_dxt1_dds(encoded, out_width, out_height, mip_levels)?
    } else {
        encoded
    };
    let mut out = Vec::new();
    dds.write(&mut out)
        .map_err(|_| TextureEncodeError::Encode)?;
    Ok((
        out,
        EncodedDdsInfo {
            width: out_width,
            height: out_height,
            format: resolved,
            mip_levels,
        },
    ))
}

/// BC1 用 legacy `DXT1` 四字符码（与 TODDS 输出一致，兼容旧纹理管线）；
/// BC7 无法用 legacy FourCC，保留 `rusty_dds` 生成的 DX10 头。
fn legacy_dxt1_dds(
    encoded: Dds,
    width: u32,
    height: u32,
    mip_levels: u32,
) -> Result<Dds, TextureEncodeError> {
    let payload = encoded.data;
    let mut legacy = Dds::new_d3d(NewD3dParams {
        height,
        width,
        depth: None,
        format: D3DFormat::DXT1,
        mipmap_levels: Some(mip_levels),
        caps2: None,
    })
    .map_err(|_| TextureEncodeError::Encode)?;
    if legacy.data.len() != payload.len() {
        return Err(TextureEncodeError::Encode);
    }
    legacy.data = payload;
    Ok(legacy)
}

fn decode_png_rgba8(png_bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), TextureEncodeError> {
    let mut decoder = png::Decoder::new(Cursor::new(png_bytes));
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = decoder
        .read_info()
        .map_err(|_| TextureEncodeError::Decode)?;
    let (width, height) = reader.info().size();
    if width == 0 || height == 0 || width > MAX_TEXTURE_SIDE || height > MAX_TEXTURE_SIDE {
        return Err(TextureEncodeError::TooLarge);
    }
    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .ok_or(TextureEncodeError::TooLarge)?;
    if pixels > MAX_TEXTURE_PIXELS {
        return Err(TextureEncodeError::TooLarge);
    }
    let max_buffer = usize::try_from(pixels)
        .ok()
        .and_then(|count| count.checked_mul(4))
        .ok_or(TextureEncodeError::TooLarge)?;
    let buffer_size = reader
        .output_buffer_size()
        .ok_or(TextureEncodeError::TooLarge)?;
    if buffer_size > max_buffer {
        return Err(TextureEncodeError::TooLarge);
    }
    let mut buffer = vec![0u8; buffer_size];
    let output = reader
        .next_frame(&mut buffer)
        .map_err(|_| TextureEncodeError::Decode)?;
    if output.bit_depth != png::BitDepth::Eight {
        return Err(TextureEncodeError::Decode);
    }
    let data = &buffer[..output.buffer_size()];
    let count = usize::try_from(pixels).map_err(|_| TextureEncodeError::TooLarge)?;
    let rgba = match output.color_type {
        png::ColorType::Rgba => {
            if data.len() != count * 4 {
                return Err(TextureEncodeError::Decode);
            }
            data.to_vec()
        }
        png::ColorType::Rgb => {
            if data.len() != count * 3 {
                return Err(TextureEncodeError::Decode);
            }
            let mut out = Vec::with_capacity(count * 4);
            for pixel in data.as_chunks::<3>().0 {
                out.extend_from_slice(pixel);
                out.push(255);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            if data.len() != count * 2 {
                return Err(TextureEncodeError::Decode);
            }
            let mut out = Vec::with_capacity(count * 4);
            for pixel in data.as_chunks::<2>().0 {
                out.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            if data.len() != count {
                return Err(TextureEncodeError::Decode);
            }
            let mut out = Vec::with_capacity(count * 4);
            for &value in data {
                out.extend_from_slice(&[value, value, value, 255]);
            }
            out
        }
        png::ColorType::Indexed => return Err(TextureEncodeError::Decode),
    };
    Ok((rgba, width, height))
}

fn next_multiple_of_four(value: u32) -> u32 {
    (value + 3) & !3
}

/// 最大边长约束后的尺寸（ADR 0041 D2）：只缩小不放大、保比例、长边等于上限，
/// 短边按整数四舍五入且不小于 1。`max_edge = None` 或未超限时原样返回。
pub fn scaled_dimensions(width: u32, height: u32, max_edge: Option<u16>) -> (u32, u32) {
    let Some(limit) = max_edge.map(u32::from) else {
        return (width, height);
    };
    if width == 0 || height == 0 || width.max(height) <= limit {
        return (width, height);
    }
    let (long, short) = (u64::from(width.max(height)), u64::from(width.min(height)));
    let limit = u64::from(limit);
    let scaled_short = ((short * limit + long / 2) / long).max(1) as u32;
    if width >= height {
        (limit as u32, scaled_short)
    } else {
        (scaled_short, limit as u32)
    }
}

/// 纯 Rust 可分离面积平均缩小（exact area box filter，ADR 0041 D2）。
///
/// 只支持缩小（调用方保证 `dst_w <= src_w` 且 `dst_h <= src_h`）；RGBA 先预乘
/// alpha 再做面积加权，输出反预乘并四舍五入回 8 位；alpha 为 0 输出透明黑。
fn resize_rgba_area(src: &[u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Vec<u8> {
    debug_assert!(dst_w > 0 && dst_h > 0 && dst_w <= src_w && dst_h <= src_h);
    let src_w_u = src_w as usize;
    let dst_w_u = dst_w as usize;
    let dst_h_u = dst_h as usize;
    let mut accumulator = vec![0f32; dst_w_u * dst_h_u * 4];
    let mut row_premul = vec![0f32; src_w_u * 4];
    let mut scaled_row = vec![0f32; dst_w_u * 4];

    let src_w_f = src_w as f32;
    let src_h_f = src_h as f32;
    let src_w64 = u64::from(src_w);
    let src_h64 = u64::from(src_h);
    let dst_w64 = u64::from(dst_w);
    let dst_h64 = u64::from(dst_h);

    for sy in 0..src_h {
        // 源行转预乘 RGBA（保持 0..255 量纲：r*a, g*a, b*a, a）。
        let row_offset = sy as usize * src_w_u * 4;
        for sx in 0..src_w_u {
            let p = row_offset + sx * 4;
            let alpha = f32::from(src[p + 3]);
            row_premul[sx * 4] = f32::from(src[p]) * alpha;
            row_premul[sx * 4 + 1] = f32::from(src[p + 1]) * alpha;
            row_premul[sx * 4 + 2] = f32::from(src[p + 2]) * alpha;
            row_premul[sx * 4 + 3] = alpha;
        }

        // 水平面积平均：输出 x 覆盖的源区间由整数分子精确表示。
        let sy64 = u64::from(sy);
        for dx in 0..dst_w_u {
            let dx64 = dx as u64;
            let start = (dx64 * src_w64) / dst_w64;
            let end_last = (((dx64 + 1) * src_w64) - 1) / dst_w64;
            let mut sum_r = 0f32;
            let mut sum_g = 0f32;
            let mut sum_b = 0f32;
            let mut sum_a = 0f32;
            for sx in start..=end_last {
                let left = (sx * dst_w64).max(dx64 * src_w64);
                let right = ((sx + 1) * dst_w64).min((dx64 + 1) * src_w64);
                let weight = (right - left) as f32;
                let index = sx as usize * 4;
                sum_r += row_premul[index] * weight;
                sum_g += row_premul[index + 1] * weight;
                sum_b += row_premul[index + 2] * weight;
                sum_a += row_premul[index + 3] * weight;
            }
            let inv = 1.0 / src_w_f;
            scaled_row[dx * 4] = sum_r * inv;
            scaled_row[dx * 4 + 1] = sum_g * inv;
            scaled_row[dx * 4 + 2] = sum_b * inv;
            scaled_row[dx * 4 + 3] = sum_a * inv;
        }

        // 垂直面积加权：源行覆盖的 dst 行由整数范围确定，逐行累加到输出缓冲。
        let first_dy = ((sy64 * dst_h64) / src_h64) as usize;
        let last_dy = ((((sy64 + 1) * dst_h64) - 1) / src_h64) as usize;
        for dy in first_dy..=last_dy {
            let dy64 = dy as u64;
            let top = (sy64 * dst_h64).max(dy64 * src_h64);
            let bottom = ((sy64 + 1) * dst_h64).min((dy64 + 1) * src_h64);
            let weight = (bottom - top) as f32;
            let dest = dy * dst_w_u * 4;
            for (index, value) in scaled_row.iter().enumerate() {
                accumulator[dest + index] += *value * weight;
            }
        }
    }

    let inv_h = 1.0 / src_h_f;
    let mut out = vec![0u8; dst_w_u * dst_h_u * 4];
    for index in 0..dst_w_u * dst_h_u {
        let base = index * 4;
        let r = accumulator[base] * inv_h;
        let g = accumulator[base + 1] * inv_h;
        let b = accumulator[base + 2] * inv_h;
        let a = accumulator[base + 3] * inv_h;
        let alpha = clamp_round_u8(a);
        if alpha == 0 {
            continue;
        }
        // 未预乘平均 alpha 与预乘颜色分量的比值即面积加权颜色。
        let avg_alpha = a.max(f32::EPSILON);
        let color_scale = 1.0 / avg_alpha;
        out[base] = clamp_round_u8(r * color_scale);
        out[base + 1] = clamp_round_u8(g * color_scale);
        out[base + 2] = clamp_round_u8(b * color_scale);
        out[base + 3] = alpha;
    }
    out
}

fn clamp_round_u8(value: f32) -> u8 {
    let rounded = (value + 0.5).floor();
    if rounded <= 0.0 {
        0
    } else if rounded >= 255.0 {
        255
    } else {
        rounded as u8
    }
}

/// 垂直翻转（RimWorld 纹理方向，对应 TODDS `-vf`）并按 `out_width/out_height`
/// 零填充（透明黑，对应 TODDS `-fs` 的 `mipmap_image` 零初始化）。
fn flip_and_pad(rgba: &[u8], width: u32, height: u32, out_width: u32, out_height: u32) -> Vec<u8> {
    let src_stride = width as usize * 4;
    let dst_stride = out_width as usize * 4;
    let mut out = vec![0u8; out_height as usize * dst_stride];
    for y in 0..height as usize {
        let src_start = (height as usize - 1 - y) * src_stride;
        let dst_start = y * dst_stride;
        out[dst_start..dst_start + src_stride]
            .copy_from_slice(&rgba[src_start..src_start + src_stride]);
    }
    out
}

fn resolve_format(requested: DdsFormat, rgba: &[u8]) -> DdsFormat {
    match requested {
        DdsFormat::Auto => {
            if rgba.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 255) {
                DdsFormat::Bc7
            } else {
                DdsFormat::Bc1
            }
        }
        other => other,
    }
}

fn mip_levels(width: u32, height: u32) -> u32 {
    let max_dimension = width.max(height).max(1);
    32 - max_dimension.leading_zeros()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_dds::{DdsView, DxgiFormat, SubresourceId};

    fn make_png(width: u32, height: u32, color: png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(color);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("写 PNG 头");
            writer.write_image_data(data).expect("写 PNG 像素");
        }
        out
    }

    fn encode(
        png_bytes: &[u8],
        format: DdsFormat,
        mipmaps: bool,
        fix_size: bool,
    ) -> (Vec<u8>, EncodedDdsInfo) {
        encode_with_edge(png_bytes, format, mipmaps, fix_size, None)
    }

    fn encode_with_edge(
        png_bytes: &[u8],
        format: DdsFormat,
        mipmaps: bool,
        fix_size: bool,
        max_edge: Option<u16>,
    ) -> (Vec<u8>, EncodedDdsInfo) {
        encode_png_bytes_to_dds(
            png_bytes,
            &RustEncodeOptions {
                format,
                mipmaps,
                fix_size,
                max_edge,
            },
        )
        .expect("编码应成功")
    }

    fn decode(bytes: &[u8]) -> Vec<u8> {
        let dds = Dds::read(bytes).expect("DDS 应可读");
        dds.decode_rgba8(SubresourceId::mip_layer(0, 0))
            .expect("DDS 应可解码")
            .pixels
    }

    #[test]
    fn auto_opaque_uses_legacy_dxt1_and_vertical_flips() {
        // 4x2：上行红、下行蓝；编码后垂直翻转 → 第 0 行应为蓝。
        let mut rgba = Vec::new();
        rgba.extend(std::iter::repeat_n([255u8, 0, 0, 255], 4).flatten());
        rgba.extend(std::iter::repeat_n([0u8, 0, 255, 255], 4).flatten());
        let png = make_png(4, 2, png::ColorType::Rgba, &rgba);

        let (bytes, info) = encode(&png, DdsFormat::Auto, false, false);
        assert_eq!(
            info,
            EncodedDdsInfo {
                width: 4,
                height: 2,
                format: DdsFormat::Bc1,
                mip_levels: 1
            }
        );
        assert_eq!(&bytes[..4], b"DDS ");
        assert_eq!(&bytes[84..88], b"DXT1", "BC1 应写 legacy DXT1 头");
        let view = DdsView::parse(&bytes).expect("解析 DDS");
        assert!(view.header10.is_none(), "legacy DDS 不应有 DX10 头");
        assert_eq!(view.get_width(), 4);
        assert_eq!(view.get_height(), 2);

        let pixels = decode(&bytes);
        assert_eq!(pixels.len(), 4 * 2 * 4);
        // 第 0 行（y=0）应来自原图底行蓝色，第 1 行来自原图顶行红色。
        assert!(pixels[2] > 200 && pixels[0] < 40, "顶行应为蓝：{pixels:?}");
        let second_row = 4 * 4;
        assert!(
            pixels[second_row] > 200 && pixels[second_row + 2] < 40,
            "底行应为红：{pixels:?}"
        );
    }

    #[test]
    fn auto_with_alpha_uses_bc7_dx10() {
        let rgba = vec![
            255, 0, 0, 128, 255, 0, 0, 128, 255, 0, 0, 128, 255, 0, 0, 128,
        ];
        let png = make_png(2, 2, png::ColorType::Rgba, &rgba);
        let (bytes, info) = encode(&png, DdsFormat::Auto, false, false);
        assert_eq!(info.format, DdsFormat::Bc7);
        assert_eq!(&bytes[84..88], b"DX10", "BC7 应写 DX10 头");
        let format = u32::from_le_bytes(bytes[128..132].try_into().expect("dxgi format"));
        assert_eq!(format, DxgiFormat::BC7_UNorm as u32);
        let view = DdsView::parse(&bytes).expect("解析 DDS");
        assert_eq!(
            view.header10.as_ref().map(|h| h.dxgi_format),
            Some(DxgiFormat::BC7_UNorm)
        );
        let pixels = decode(&bytes);
        assert!(
            (100..=150).contains(&pixels[3]),
            "alpha 应近似保留：{pixels:?}"
        );
    }

    #[test]
    fn bc1_discards_alpha() {
        let rgba = vec![
            10, 20, 30, 64, 10, 20, 30, 64, 10, 20, 30, 64, 10, 20, 30, 64,
        ];
        let png = make_png(2, 2, png::ColorType::Rgba, &rgba);
        let (bytes, info) = encode(&png, DdsFormat::Bc1, false, false);
        assert_eq!(info.format, DdsFormat::Bc1);
        assert_eq!(&bytes[84..88], b"DXT1");
        let pixels = decode(&bytes);
        assert_eq!(pixels[3], 255, "BC1 输出无 alpha，解码应视为不透明");
    }

    #[test]
    fn fix_size_pads_to_multiple_of_four_with_transparent_black() {
        // 3x1 不透明红；补齐到 4x4 后透明补齐像素触发 Auto → BC7。
        let rgba = vec![255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255];
        let png = make_png(3, 1, png::ColorType::Rgba, &rgba);
        let (bytes, info) = encode(&png, DdsFormat::Auto, false, true);
        assert_eq!(
            info,
            EncodedDdsInfo {
                width: 4,
                height: 4,
                format: DdsFormat::Bc7,
                mip_levels: 1
            }
        );
        let pixels = decode(&bytes);
        assert!(
            pixels[0] > 220 && pixels[3] > 220,
            "原像素应保留：{pixels:?}"
        );
        let padding = 3 * 4;
        assert_eq!(pixels[padding + 3], 0, "补齐像素应为透明黑：{pixels:?}");
    }

    #[test]
    fn mipmaps_generate_full_chain() {
        let rgba = [200u8, 120, 40, 255].repeat(4 * 4);
        let png = make_png(4, 4, png::ColorType::Rgba, &rgba);
        let (bytes, info) = encode(&png, DdsFormat::Bc1, true, true);
        assert_eq!(info.mip_levels, 3, "4x4 应为 4/2/1 三级");
        let view = DdsView::parse(&bytes).expect("解析 DDS");
        assert_eq!(view.header.mip_map_count, Some(3));
        // BC1：每级至少 1 个 8 字节块，4x4 / 2x2 / 1x1 共 24 字节。
        assert_eq!(view.data.len(), 24);
    }

    #[test]
    fn non_multiple_of_four_without_fix_size_is_encoded() {
        let rgba = [255u8, 255, 255, 255].repeat(3 * 2);
        let png = make_png(3, 2, png::ColorType::Rgba, &rgba);
        let (bytes, info) = encode(&png, DdsFormat::Bc1, false, false);
        assert_eq!((info.width, info.height), (3, 2));
        let view = DdsView::parse(&bytes).expect("解析 DDS");
        assert_eq!((view.get_width(), view.get_height()), (3, 2));
        assert_eq!(view.data.len(), 8, "3x2 落在一个 4x4 块内");
    }

    #[test]
    fn expands_rgb_png_to_opaque_bc1() {
        let rgb = [30u8, 60, 90].repeat(2 * 2);
        let png = make_png(2, 2, png::ColorType::Rgb, &rgb);
        let (bytes, info) = encode(&png, DdsFormat::Auto, false, false);
        assert_eq!(info.format, DdsFormat::Bc1);
        let pixels = decode(&bytes);
        assert!(pixels[0] < 60 && pixels[1] < 90 && pixels[2] < 120);
        assert_eq!(pixels[3], 255, "RGB PNG 应补不透明 alpha");
    }

    #[test]
    fn invalid_png_and_paths_do_not_leak_in_errors() {
        let err = encode_png_bytes_to_dds(
            b"not a png",
            &RustEncodeOptions {
                format: DdsFormat::Auto,
                mipmaps: true,
                fix_size: true,
                max_edge: None,
            },
        )
        .expect_err("坏 PNG 应失败");
        assert_eq!(err, TextureEncodeError::Decode);
        assert_eq!(err.reason_code(), "encode_failed");
        assert!(!err.to_string().contains('/'));
        assert!(!err.to_string().contains('\\'));

        let path = std::env::temp_dir().join("riman-missing-source.png");
        let err = encode_png_to_dds(
            &path,
            &path.with_extension("dds"),
            &RustEncodeOptions {
                format: DdsFormat::Auto,
                mipmaps: false,
                fix_size: false,
                max_edge: None,
            },
        )
        .expect_err("不存在的输入应失败");
        assert_eq!(err, TextureEncodeError::Read);
        assert_eq!(err.reason_code(), "io_error");
        assert!(!err.to_string().contains("riman-missing-source"));
    }

    #[test]
    fn scaled_dimensions_keeps_aspect_and_never_upscales() {
        assert_eq!(scaled_dimensions(2048, 1024, Some(1024)), (1024, 512));
        assert_eq!(scaled_dimensions(1024, 2048, Some(1024)), (512, 1024));
        assert_eq!(scaled_dimensions(1000, 1000, Some(512)), (512, 512));
        assert_eq!(scaled_dimensions(300, 200, Some(512)), (300, 200));
        assert_eq!(scaled_dimensions(1000, 1, Some(512)), (512, 1));
        assert_eq!(scaled_dimensions(999, 998, Some(512)), (512, 511));
        assert_eq!(scaled_dimensions(800, 600, None), (800, 600));
    }

    #[test]
    fn resize_area_downscales_and_averages_pixels() {
        // 4x1: 左半红、右半蓝，缩到 2x1 应取面积平均。
        let mut src = Vec::new();
        for _ in 0..2 {
            src.extend_from_slice(&[255, 0, 0, 255]);
        }
        for _ in 0..2 {
            src.extend_from_slice(&[0, 0, 255, 255]);
        }
        let out = resize_rgba_area(&src, 4, 1, 2, 1);
        assert_eq!(out.len(), 2 * 4);
        // 每半保留纯色。
        assert_eq!(&out[0..4], &[255, 0, 0, 255]);
        assert_eq!(&out[4..8], &[0, 0, 255, 255]);

        // 2x2 棋盘缩到 1x1：四像素等权平均。
        let src = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let out = resize_rgba_area(&src, 2, 2, 1, 1);
        assert_eq!(out, vec![128, 128, 128, 255]);
    }

    #[test]
    fn resize_premultiplies_alpha_to_avoid_dark_fringes() {
        // 左半透明红（alpha 0）、右半不透明红（alpha 255），缩到 1x1。
        // 非预乘平均 alpha=128、红色应仍为 255；若未预乘会得到暗红。
        let src = vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255];
        let out = resize_rgba_area(&src, 4, 1, 1, 1);
        assert_eq!(out[3], 128);
        assert!(out[0] >= 250, "透明边缘不应发黑：{out:?}");
    }

    #[test]
    fn max_edge_scales_before_flip_and_regenerates_mipmaps() {
        // 8x4：上半红、下半蓝，缩到长边 4 应为 4x2，之后垂直翻转（第 0 行来自原图底行蓝）。
        let mut rgba = Vec::new();
        for _ in 0..2 {
            for _ in 0..8 {
                rgba.extend_from_slice(&[255, 0, 0, 255]);
            }
        }
        for _ in 0..2 {
            for _ in 0..8 {
                rgba.extend_from_slice(&[0, 0, 255, 255]);
            }
        }
        let png = make_png(8, 4, png::ColorType::Rgba, &rgba);
        let (bytes, info) = encode_with_edge(&png, DdsFormat::Auto, true, false, Some(4));
        assert_eq!(
            info,
            EncodedDdsInfo {
                width: 4,
                height: 2,
                format: DdsFormat::Bc1,
                mip_levels: 3, // 4x2 → 2x1 → 1x1
            }
        );
        let pixels = decode(&bytes);
        // 第 0 行应来自原图底行蓝色。
        assert!(pixels[2] > 200 && pixels[0] < 40, "顶行应为蓝：{pixels:?}");
        assert_eq!(bytes[28..32], 3u32.to_le_bytes(), "mip 数应为 3");
    }

    #[test]
    fn max_edge_pads_after_scaling_when_fix_size_is_on() {
        // 6x3 缩到长边 4 → 4x2（已是 4 的倍数）；换 5x3 → 4x2 不改；验证 fix_size 补齐。
        let rgba = [200u8, 100, 50, 255].repeat(5 * 3);
        let png = make_png(5, 3, png::ColorType::Rgba, &rgba);
        let (_bytes, info) = encode_with_edge(&png, DdsFormat::Bc1, false, true, Some(4));
        assert_eq!(
            (info.width, info.height),
            (4, 4),
            "缩放后长边 4、短边 2 补齐到 4"
        );
        let (_bytes, info) = encode_with_edge(&png, DdsFormat::Bc1, false, true, None);
        assert_eq!(
            (info.width, info.height),
            (8, 4),
            "未超限时保持原尺寸再补齐"
        );
    }
}

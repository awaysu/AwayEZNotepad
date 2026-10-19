//! Traditional Chinese font selection.
//!
//! egui's bundled fonts have no CJK glyphs, so a system font is loaded.
//! Collections such as PingFang.ttc (macOS) or NotoSansCJK.ttc (Linux)
//! contain Japanese / Simplified / Traditional faces with different glyph
//! shapes for the same code point; face 0 is usually *not* Traditional.
//! We read the family names of every face and pick the Traditional Chinese
//! one (TC / Hant / 繁 / 正黑 …), so text renders with Taiwan glyph forms.

use egui::{FontData, FontDefinitions, FontFamily};
use read_fonts::{FileRef, TableProvider, types::NameId};
use std::sync::Arc;

/// Candidate files, Traditional-Chinese fonts first on each platform.
const CANDIDATES: &[&str] = &[
    // Windows: 微軟正黑體, 細明體, then Simplified as a last resort.
    "C:\\Windows\\Fonts\\msjh.ttc",
    "C:\\Windows\\Fonts\\mingliu.ttc",
    "C:\\Windows\\Fonts\\msyh.ttc",
    "C:\\Windows\\Fonts\\simsun.ttc",
    // macOS: 蘋方 (has a TC face; on recent macOS it lives in the font
    // asset store, see `macos_asset_fonts`), 黑體-繁, then 宋體.
    "/System/Library/Fonts/PingFang.ttc",
    "/System/Library/Fonts/STHeiti Medium.ttc",
    "/System/Library/Fonts/STHeiti Light.ttc",
    "/System/Library/Fonts/Supplemental/Songti.ttc",
    "/Library/Fonts/Arial Unicode.ttf",
    // Linux: Noto Sans CJK (TC face inside the .ttc, or the TC-only file).
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJKtc-Regular.otf",
    "/usr/share/fonts/noto-cjk/NotoSansCJKtc-Regular.otf",
    "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc",
    "/usr/share/fonts/truetype/arphic/uming.ttc",
    "/usr/share/fonts/truetype/arphic/ukai.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    "/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc",
    "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
    "/usr/share/fonts/google-droid/DroidSansFallbackFull.ttf",
];

/// Bold faces, used for the note tree. Collections (PingFang, Noto) carry
/// the bold face inside the same file; Windows ships it separately.
const BOLD_CANDIDATES: &[&str] = &[
    "C:\\Windows\\Fonts\\msjhbd.ttc",
    "C:\\Windows\\Fonts\\msyhbd.ttc",
    "/System/Library/Fonts/PingFang.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc",
    "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Bold.ttc",
    "/usr/share/fonts/noto/NotoSansCJK-Bold.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
];

/// Name of the egui font family that renders bold text.
pub const BOLD_FAMILY: &str = "bold";

/// `FontId` for bold proportional text of the given size.
pub fn bold(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name(BOLD_FAMILY.into()))
}

/// Score ≥ 3 means Traditional Chinese (Taiwan); HK is close; Simplified,
/// Japanese and Korean faces score below zero.
pub fn tc_score(names: &[String]) -> i32 {
    let mut best = 0;
    for n in names {
        let lower = n.to_lowercase();
        let tokens: Vec<&str> = lower
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty())
            .collect();
        let has = |t: &str| tokens.contains(&t);
        let s = if has("tc")
            || has("hant")
            || has("tw")
            || lower.contains("traditional")
            || lower.contains("jhenghei")
            || lower.contains("mingliu")
            || n.contains('繁')
            || n.contains("正黑")
            || n.contains("明體")
        {
            3
        } else if has("hk") || n.contains("香港") {
            2
        } else if has("sc")
            || has("hans")
            || has("gb")
            || has("jp")
            || has("kr")
            || lower.contains("simplified")
            || n.contains('简')
        {
            -1
        } else {
            0
        };
        best = if best == 0 { s } else { best.max(s) };
    }
    best
}

/// Family names of every face in a font file or collection.
pub fn face_names(data: &[u8]) -> Vec<Vec<String>> {
    let Ok(file) = FileRef::new(data) else {
        return Vec::new();
    };
    file.fonts()
        .map(|font| {
            // Family names first (the first one is the display name),
            // then subfamily names such as "Bold" so weights can be told apart.
            let mut names = Vec::new();
            let mut styles = Vec::new();
            if let Ok(font) = font
                && let Ok(name) = font.name()
            {
                let data = name.string_data();
                for rec in name.name_record() {
                    let id = rec.name_id();
                    let bucket =
                        if id == NameId::FAMILY_NAME || id == NameId::TYPOGRAPHIC_FAMILY_NAME {
                            &mut names
                        } else if id == NameId::SUBFAMILY_NAME
                            || id == NameId::TYPOGRAPHIC_SUBFAMILY_NAME
                        {
                            &mut styles
                        } else {
                            continue;
                        };
                    if let Ok(s) = rec.string(data) {
                        let s = s.to_string();
                        if !bucket.contains(&s) {
                            bucket.push(s);
                        }
                    }
                }
            }
            names.extend(styles);
            names
        })
        .collect()
}

/// Best (face index, score, display name) in a font file.
pub fn best_face(data: &[u8]) -> Option<(u32, i32, String)> {
    face_names(data)
        .into_iter()
        .enumerate()
        .map(|(i, names)| {
            let label = names.first().cloned().unwrap_or_default();
            (i as u32, tc_score(&names), label)
        })
        .max_by_key(|(i, score, _)| (*score, std::cmp::Reverse(*i)))
}

/// True when a face's family / subfamily names say it is bold or semibold.
pub fn is_bold(names: &[String]) -> bool {
    names.iter().any(|n| {
        let l = n.to_lowercase();
        l.contains("bold") || l.contains("semibold") || n.contains('粗')
    })
}

/// Best bold Traditional Chinese face in a font file, if it has one.
pub fn best_bold_face(data: &[u8]) -> Option<(u32, i32, String)> {
    face_names(data)
        .into_iter()
        .enumerate()
        .filter(|(_, names)| is_bold(names))
        .map(|(i, names)| {
            let label = names.first().cloned().unwrap_or_default();
            (i as u32, tc_score(&names), label)
        })
        .max_by_key(|(i, score, _)| (*score, std::cmp::Reverse(*i)))
}

/// Bold companion of [`choose_cjk_font`]: first file with a bold face,
/// preferring Traditional Chinese ones.
pub fn choose_cjk_bold_font() -> Option<ChosenFont> {
    let mut fallback: Option<ChosenFont> = None;
    let mut paths: Vec<String> = BOLD_CANDIDATES.iter().map(|s| s.to_string()).collect();
    if cfg!(target_os = "macos") {
        paths.extend(macos_asset_fonts("PingFang.ttc"));
    }
    for path in paths {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Some((index, score, name)) = best_bold_face(&bytes) else {
            continue;
        };
        if score < 0 {
            continue;
        }
        let chosen = ChosenFont {
            path,
            index,
            name,
            traditional: score >= 3,
            bytes,
        };
        if chosen.traditional {
            return Some(chosen);
        }
        if fallback.is_none() {
            fallback = Some(chosen);
        }
    }
    fallback
}

/// macOS 11+ keeps PingFang.ttc in the downloadable font asset store
/// (`/System/Library/AssetsV2/com_apple_MobileAsset_Font*/<hash>.asset/AssetData/`).
fn macos_asset_fonts(name: &str) -> Vec<String> {
    let mut found = Vec::new();
    let Ok(stores) = std::fs::read_dir("/System/Library/AssetsV2") else {
        return found;
    };
    for store in stores.flatten() {
        if !store
            .file_name()
            .to_string_lossy()
            .starts_with("com_apple_MobileAsset_Font")
        {
            continue;
        }
        let Ok(assets) = std::fs::read_dir(store.path()) else {
            continue;
        };
        for asset in assets.flatten() {
            let p = asset.path().join("AssetData").join(name);
            if p.is_file() {
                found.push(p.to_string_lossy().into_owned());
            }
        }
    }
    found.sort();
    found
}

/// Candidate files in order of preference.
fn candidates() -> Vec<String> {
    let mut list: Vec<String> = CANDIDATES.iter().map(|s| s.to_string()).collect();
    if cfg!(target_os = "macos") {
        // Right after the static PingFang path.
        let pos = list
            .iter()
            .position(|p| p.ends_with("PingFang.ttc"))
            .map_or(0, |i| i + 1);
        for (k, p) in macos_asset_fonts("PingFang.ttc").into_iter().enumerate() {
            list.insert(pos + k, p);
        }
    }
    list
}

pub struct ChosenFont {
    pub path: String,
    pub index: u32,
    pub name: String,
    pub traditional: bool,
    pub bytes: Vec<u8>,
}

/// First Traditional-Chinese face found; otherwise the first CJK font found.
pub fn choose_cjk_font() -> Option<ChosenFont> {
    let mut fallback: Option<ChosenFont> = None;
    for path in candidates() {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let (index, score, name) = best_face(&bytes).unwrap_or((0, 0, String::new()));
        let chosen = ChosenFont {
            path,
            index,
            name,
            traditional: score >= 3,
            bytes,
        };
        if chosen.traditional {
            return Some(chosen);
        }
        if fallback.is_none() {
            fallback = Some(chosen);
        }
    }
    fallback
}

/// Install the CJK font as fallback for both proportional and monospace
/// text. Returns a description for the About window.
pub fn setup_fonts(ctx: &egui::Context) -> String {
    let mut fonts = FontDefinitions::default();
    // Monochrome emoji used for the light-blue toolbar/tree icons.
    fonts.font_data.insert(
        "noto-emoji-mono".into(),
        Arc::new(FontData::from_static(super::icons::ICON_FONT)),
    );
    fonts.families.insert(
        FontFamily::Name(super::icons::ICON_FAMILY.into()),
        vec!["noto-emoji-mono".into()],
    );
    let desc = match choose_cjk_font() {
        Some(f) => {
            log::info!(
                "CJK font: {} (face {}, \"{}\", traditional={})",
                f.path,
                f.index,
                f.name,
                f.traditional
            );
            let desc = format!("{} ({})", f.name, f.path);
            let mut data = FontData::from_owned(f.bytes);
            data.index = f.index;
            fonts.font_data.insert("cjk".into(), Arc::new(data));
            for fam in [FontFamily::Proportional, FontFamily::Monospace] {
                fonts.families.entry(fam).or_default().push("cjk".into());
            }
            desc
        }
        None => {
            log::warn!("no CJK system font found; Chinese text may not render");
            String::new()
        }
    };
    // Bold family for the note tree: the bold CJK face first, then the
    // regular proportional chain so Latin text and symbols still resolve.
    let mut bold_chain: Vec<String> = Vec::new();
    match choose_cjk_bold_font() {
        Some(f) => {
            log::info!("bold font: {} (face {}, \"{}\")", f.path, f.index, f.name);
            let mut data = FontData::from_owned(f.bytes);
            data.index = f.index;
            fonts.font_data.insert("cjk-bold".into(), Arc::new(data));
            bold_chain.push("cjk-bold".into());
        }
        None => log::warn!("no bold CJK font found; tree names use the regular face"),
    }
    bold_chain.extend(
        fonts
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default(),
    );
    fonts
        .families
        .insert(FontFamily::Name(BOLD_FAMILY.into()), bold_chain);
    ctx.set_fonts(fonts);
    desc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn scores_traditional_faces_highest() {
        assert_eq!(tc_score(&s(&["Noto Sans CJK TC"])), 3);
        assert_eq!(tc_score(&s(&["PingFang TC", "蘋方-繁"])), 3);
        assert_eq!(tc_score(&s(&["Microsoft JhengHei", "微軟正黑體"])), 3);
        assert_eq!(tc_score(&s(&["Noto Sans CJK HK"])), 2);
        assert_eq!(tc_score(&s(&["Noto Sans CJK SC"])), -1);
        assert_eq!(tc_score(&s(&["Noto Sans CJK JP"])), -1);
        assert_eq!(tc_score(&s(&["PingFang SC", "苹方-简"])), -1);
        assert_eq!(tc_score(&s(&["WenQuanYi Micro Hei"])), 0);
    }

    #[test]
    fn recognises_bold_faces() {
        assert!(is_bold(&s(&["Microsoft JhengHei", "Bold"])));
        assert!(is_bold(&s(&["PingFang TC", "Semibold"])));
        assert!(!is_bold(&s(&["Microsoft JhengHei", "Regular"])));
        if let Ok(bytes) = std::fs::read("C:\\Windows\\Fonts\\msjhbd.ttc") {
            let (_, score, name) = best_bold_face(&bytes).unwrap();
            assert!(score >= 3, "{name}");
        }
    }

    #[test]
    fn picks_tc_face_on_this_machine_if_available() {
        // Runs on Windows dev machines / CI; skipped where the font is absent.
        if let Ok(bytes) = std::fs::read("C:\\Windows\\Fonts\\msjh.ttc") {
            let (_, score, name) = best_face(&bytes).unwrap();
            assert!(score >= 3, "{name}");
        }
        for p in [
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/System/Library/Fonts/PingFang.ttc",
        ] {
            if let Ok(bytes) = std::fs::read(p) {
                let (idx, score, name) = best_face(&bytes).unwrap();
                assert!(score >= 3, "{p}: face {idx} {name}");
            }
        }
    }
}

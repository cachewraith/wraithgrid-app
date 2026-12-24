//! Letters for the interface's languages (#287). The bundled Geist has the Latin, Vietnamese and
//! Khmer ones (`scripts/build-ui-fonts.py`). Japanese, Korean and Chinese are too big to bundle
//! (9 to 17 MB): the computer's own font is used, and where there is none (some Linux systems)
//! Noto Sans is downloaded into `<userData>/fonts` when the language is chosen, from a fixed
//! address and checked against its SHA-256.

use std::path::{Path, PathBuf};

use wraithgrid_i18n::Lang;

use crate::update::{download, sha256_file, DownloadProgress};

pub struct FontFile {
    pub name: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

pub struct LangFont {
    /// Families that have the language's letters, the systems' own first. Windows and macOS give
    /// some by the name in the system's language.
    pub families: &'static [&'static str],
    /// The family of `files`.
    pub family: &'static str,
    /// Regular and Bold.
    pub files: [FontFile; 2],
}

macro_rules! noto {
    ($dir:literal, $style:literal, $bytes:literal, $sha:literal) => {
        FontFile {
            name: concat!("NotoSans", $dir, "-", $style, ".otf"),
            // A tag of notofonts/noto-cjk; the hash keeps the file from changing under us.
            url: concat!(
                "https://raw.githubusercontent.com/notofonts/noto-cjk/Sans2.004/Sans/SubsetOTF/",
                $dir,
                "/NotoSans",
                $dir,
                "-",
                $style,
                ".otf"
            ),
            bytes: $bytes,
            sha256: $sha,
        }
    };
}

static JA: LangFont = LangFont {
    families: &[
        "Hiragino Sans",
        "ヒラギノ角ゴシック",
        "Yu Gothic UI",
        "Meiryo",
        "メイリオ",
        "Noto Sans JP",
        "Noto Sans CJK JP",
        "Source Han Sans JP",
        "Source Han Sans",
        "IPAexGothic",
        "IPAGothic",
        "TakaoGothic",
        "VL Gothic",
    ],
    family: "Noto Sans JP",
    files: [
        noto!(
            "JP",
            "Regular",
            4_533_028,
            "dff723ba59d57d136764a04b9b2d03205544f7cd785a711442d6d2d085ac5073"
        ),
        noto!(
            "JP",
            "Bold",
            4_656_448,
            "1b0edfb500b73a4fa8a4fcaae1bbbd403994e08e73e3e0da37e70d3853f42c5f"
        ),
    ],
};

static KO: LangFont = LangFont {
    families: &[
        "Apple SD Gothic Neo",
        "Apple SD 산돌고딕 Neo",
        "Malgun Gothic",
        "맑은 고딕",
        "Noto Sans KR",
        "Noto Sans CJK KR",
        "Source Han Sans KR",
        "Source Han Sans K",
        "NanumGothic",
        "UnDotum",
    ],
    family: "Noto Sans KR",
    files: [
        noto!(
            "KR",
            "Regular",
            4_644_748,
            "69975a0ac8472717870aefeab0a4d52739308d90856b9955313b2ad5e0148d68"
        ),
        noto!(
            "KR",
            "Bold",
            4_816_044,
            "5a6ceb287ed2fc6cfc6213144ebea68cbd94b20fc9eb873d8486493bf02d9bda"
        ),
    ],
};

static ZH: LangFont = LangFont {
    families: &[
        "PingFang SC",
        "苹方-简",
        "Microsoft YaHei UI",
        "Microsoft YaHei",
        "微软雅黑",
        "Noto Sans SC",
        "Noto Sans CJK SC",
        "Source Han Sans SC",
        "Source Han Sans CN",
        "WenQuanYi Micro Hei",
        "WenQuanYi Zen Hei",
    ],
    family: "Noto Sans SC",
    files: [
        noto!(
            "SC",
            "Regular",
            8_331_336,
            "faa6c9df652116dde789d351359f3d7e5d2285a2b2a1f04a2d7244df706d5ea9"
        ),
        noto!(
            "SC",
            "Bold",
            8_543_168,
            "c6cb5a93abaa9edc8ee7463b7ebb7f42d618d40e6ed2f7a5371c97b0b64767c0"
        ),
    ],
};

/// The font a language needs beside the bundled one.
pub fn for_lang(lang: Lang) -> Option<&'static LangFont> {
    match lang {
        Lang::Ja => Some(&JA),
        Lang::Ko => Some(&KO),
        Lang::ZhCn => Some(&ZH),
        _ => None,
    }
}

impl LangFont {
    /// The first of its families this computer has (`names`: every font family there is).
    pub fn installed(&self, names: &[String]) -> Option<&'static str> {
        self.families
            .iter()
            .find(|f| names.iter().any(|n| n == *f))
            .copied()
    }

    /// The download's size.
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    /// The downloaded files, once every one is there whole.
    pub fn downloaded(&self, dir: &Path) -> Option<Vec<PathBuf>> {
        self.files
            .iter()
            .map(|f| {
                let path = dir.join(f.name);
                let whole = std::fs::metadata(&path).is_ok_and(|m| m.len() == f.bytes);
                whole.then_some(path)
            })
            .collect()
    }

    /// Downloads what isn't there yet; `progress` gets the percent of the whole.
    pub fn download(&self, dir: &Path, progress: &mut dyn FnMut(u8)) -> Result<(), String> {
        self.download_with(dir, progress, &|url, to, on| {
            download(url, to, on, &|| false)
        })
    }

    fn download_with(
        &self,
        dir: &Path,
        progress: &mut dyn FnMut(u8),
        get: &Get,
    ) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let mut before = 0;
        for f in &self.files {
            let path = dir.join(f.name);
            if !std::fs::metadata(&path).is_ok_and(|m| m.len() == f.bytes) {
                let part = dir.join(format!("{}.part", f.name));
                let got = get(f.url, &part, &mut |p| {
                    progress(((before + p.done) * 100 / self.bytes()).min(100) as u8)
                })
                .and_then(|()| match sha256_file(&part) {
                    Ok(sha) if sha == f.sha256 => Ok(()),
                    Ok(_) => Err("the downloaded file is damaged".to_string()),
                    Err(e) => Err(e.to_string()),
                })
                .and_then(|()| std::fs::rename(&part, &path).map_err(|e| e.to_string()));
                if let Err(e) = got {
                    let _ = std::fs::remove_file(&part);
                    return Err(e);
                }
            }
            before += f.bytes;
        }
        Ok(())
    }
}

type Get = dyn Fn(&str, &Path, &mut dyn FnMut(DownloadProgress)) -> Result<(), String>;

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wg-ui-fonts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn only_the_big_scripts_need_a_font() {
        let need: Vec<Lang> = Lang::ALL
            .into_iter()
            .filter(|l| for_lang(*l).is_some())
            .collect();
        assert_eq!(need, [Lang::Ja, Lang::Ko, Lang::ZhCn]);
        for f in need.iter().flat_map(|l| &for_lang(*l).unwrap().files) {
            assert!(f
                .url
                .starts_with("https://raw.githubusercontent.com/notofonts/noto-cjk/Sans2.004/"));
            assert!(f.url.ends_with(f.name));
            assert_eq!(f.sha256.len(), 64);
        }
    }

    #[test]
    fn the_computers_own_font_comes_first() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(JA.installed(&names(&["Arial", "Noto Sans CJK KR"])), None);
        let both = names(&["Noto Sans CJK JP", "Yu Gothic UI"]);
        assert_eq!(JA.installed(&both), Some("Yu Gothic UI"));
        // What it downloads is found again by name.
        for l in [&JA, &KO, &ZH] {
            assert_eq!(l.installed(&names(&[l.family])), Some(l.family));
        }
    }

    /// The hash of "abc", so a made-up font passes the check.
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn tiny(second: &'static str) -> LangFont {
        let file = |name, sha256| FontFile {
            name,
            url: name,
            bytes: 3,
            sha256,
        };
        LangFont {
            families: &["Tiny"],
            family: "Tiny",
            files: [file("a.otf", ABC), file("b.otf", second)],
        }
    }

    #[test]
    fn a_download_is_checked_and_kept_once_whole() {
        let d = dir("ok");
        let font = tiny(ABC);
        assert_eq!(font.downloaded(&d), None);
        let mut seen = vec![];
        let get: &Get = &|_, to, on| {
            std::fs::write(to, "abc").map_err(|e| e.to_string())?;
            on(DownloadProgress {
                percent: 100,
                done: 3,
                total: Some(3),
            });
            Ok(())
        };
        font.download_with(&d, &mut |p| seen.push(p), get).unwrap();
        assert_eq!(seen, [50, 100]);
        assert_eq!(font.downloaded(&d).unwrap().len(), 2);
        // Nothing is fetched twice.
        font.download_with(&d, &mut |_| {}, &|_, _, _| Err("again".into()))
            .unwrap();
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_damaged_or_stopped_download_leaves_no_font() {
        let d = dir("bad");
        let font = tiny("00");
        let get: &Get = &|_, to, _| std::fs::write(to, "abc").map_err(|e| e.to_string());
        assert!(font
            .download_with(&d, &mut |_| {}, get)
            .unwrap_err()
            .contains("damaged"));
        assert_eq!(font.downloaded(&d), None);
        assert!(!d.join("b.otf.part").exists() && !d.join("b.otf").exists());
        let stop: &Get = &|_, to, _| {
            let _ = std::fs::write(to, "a");
            Err("the line dropped".into())
        };
        let err = tiny(ABC).download_with(&d, &mut |_| {}, stop).unwrap_err();
        assert_eq!(err, "the line dropped");
        std::fs::remove_dir_all(d).unwrap();
    }
}

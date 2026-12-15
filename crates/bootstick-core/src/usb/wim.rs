//! Direct binary WIM/ESD header and XML metadata parser for inspecting Windows ISO editions,
//! architectures, languages, and OS versions without invoking `dism.exe` or requiring elevation.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::error::{BootstickError, Result};
use crate::usb::MIB;
use quick_xml::{events::Event, Reader};

/// OS family detected inside an inspected Windows ISO image (includes `Windows10` so we can
/// cleanly detect and reject unsupported Windows 10 ISOs with an explicit message).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedIsoOs {
    Windows11,
    Windows10,
}

/// Edition metadata extracted from a single `<IMAGE>` entry inside `install.wim` / `install.esd`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IsoEdition {
    pub index: u32,
    pub name: String,
    pub edition_id: String,
    pub architecture: Option<String>,
    pub languages: Vec<String>,
    pub version_major: Option<u32>,
    pub version_build: Option<u32>,
    pub(crate) extra_text: String,
}

impl IsoEdition {
    fn has_text(&self, s: &str) -> bool {
        self.name.to_lowercase().contains(s) || self.extra_text.to_lowercase().contains(s)
    }
}

/// Reads Windows edition and language metadata directly from the binary WIM/ESD header
/// (documented Microsoft WIM format: 24-byte XML resource header at byte offset 72,
/// pointing to a UTF-16LE XML payload). Works instantly without `dism.exe` and without
/// Administrator privileges.
pub fn read_wim_images(path: &Path) -> Result<Vec<IsoEdition>> {
    let mut f = File::open(path)?;
    let (file_len, mut hdr) = (f.metadata()?.len(), [0u8; 208]);
    f.read_exact(&mut hdr)?;
    if &hdr[..8] != b"MSWIM\0\0\0" {
        return Err(BootstickError::IsoInvalid(
            "File does not have a valid WIM/ESD header (MSWIM).".into(),
        ));
    }
    let rh = &hdr[72..96];
    let mut sb = [0u8; 8];
    sb[..7].copy_from_slice(&rh[..7]);
    let (xml_sz, flags, xml_off) = (
        u64::from_le_bytes(sb),
        rh[7],
        u64::from_le_bytes(rh[8..16].try_into().unwrap()),
    );
    // Reject compressed (0x04) or spanned (0x08) XML resource blocks.
    if (flags & 0x0C) != 0 {
        return Err(BootstickError::IsoInvalid(
            "WIM XML metadata is compressed or spanned.".into(),
        ));
    }
    if xml_sz == 0 || xml_sz > 32 * MIB || xml_off.checked_add(xml_sz).is_none_or(|e| e > file_len)
    {
        return Err(BootstickError::IsoInvalid(format!(
            "Implausible WIM XML range ({xml_sz} bytes at {xml_off})."
        )));
    }
    f.seek(SeekFrom::Start(xml_off))?;
    let mut raw = vec![0u8; xml_sz as usize];
    f.read_exact(&mut raw)?;
    parse_wim_xml(
        String::from_utf16_lossy(&crate::system::utf16_le_to_u16(&raw))
            .trim_start_matches('\u{feff}'),
    )
}

/// Parses the `<WIM>` XML metadata payload into a list of [`IsoEdition`] entries.
pub fn parse_wim_xml(xml: &str) -> Result<Vec<IsoEdition>> {
    let (mut r, mut buf, mut imgs, mut cur, mut path) = (
        Reader::from_str(xml),
        Vec::new(),
        Vec::new(),
        None::<(IsoEdition, Option<String>, Option<String>)>,
        Vec::<String>::new(),
    );
    loop {
        match r.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_uppercase();
                if tag == "IMAGE" && path.last().map(String::as_str) == Some("WIM") {
                    let index = e
                        .attributes()
                        .flatten()
                        .find(|a| a.key.as_ref().eq_ignore_ascii_case(b"INDEX"))
                        .and_then(|a| a.unescape_value().ok()?.trim().parse().ok())
                        .unwrap_or(0);
                    cur = Some((
                        IsoEdition {
                            index,
                            ..Default::default()
                        },
                        None,
                        None,
                    ));
                }
                path.push(tag);
            }
            Ok(Event::End(_)) => {
                if path.pop().as_deref() == Some("IMAGE")
                    && path.last().map(String::as_str) == Some("WIM")
                {
                    if let Some((mut img, disp, desc)) = cur.take() {
                        if img.name.is_empty() {
                            img.name = disp
                                .clone()
                                .or_else(|| desc.clone())
                                .unwrap_or_else(|| img.edition_id.clone());
                        }
                        img.extra_text =
                            format!("{} {}", disp.unwrap_or_default(), desc.unwrap_or_default());
                        imgs.push(img);
                    }
                }
            }
            Ok(Event::Text(t)) => {
                let text = t
                    .unescape()
                    .map(|c| c.trim().to_string())
                    .unwrap_or_default();
                if let (false, Some((img, disp, desc))) = (text.is_empty(), cur.as_mut()) {
                    let tail: Vec<&str> = path.iter().rev().take(3).map(String::as_str).collect();
                    match tail.as_slice() {
                        ["NAME", "IMAGE", ..] => img.name = text,
                        ["DISPLAYNAME", "IMAGE", ..] => *disp = Some(text),
                        ["DESCRIPTION", "IMAGE", ..] => *desc = Some(text),
                        ["EDITIONID", "WINDOWS", ..] => img.edition_id = text,
                        ["ARCH", "WINDOWS", ..] => {
                            img.architecture = Some(
                                match text.as_str() {
                                    "9" => "x64",
                                    "12" => "arm64",
                                    "0" => "x86",
                                    o => o,
                                }
                                .into(),
                            )
                        }
                        ["MAJOR", "VERSION", "WINDOWS"] => img.version_major = text.parse().ok(),
                        ["BUILD", "VERSION", "WINDOWS"] => img.version_build = text.parse().ok(),
                        ["LANGUAGE", "LANGUAGES", ..]
                            if !img.languages.iter().any(|l| l.eq_ignore_ascii_case(&text)) =>
                        {
                            img.languages.push(text)
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Eof) => return Ok(imgs),
            Ok(_) => {}
            Err(e) => return Err(BootstickError::Xml(format!("WIM XML error: {e}"))),
        }
        buf.clear();
    }
}

/// Collects the deduplicated (case-insensitive) union of language tags across all images.
pub fn collect_wim_languages(imgs: &[IsoEdition]) -> Vec<String> {
    let mut out = Vec::new();
    for l in imgs.iter().flat_map(|i| &i.languages) {
        if !out.iter().any(|e: &String| e.eq_ignore_ascii_case(l)) {
            out.push(l.clone());
        }
    }
    out
}

/// Detects Windows 11 vs. Windows 10 primarily from `<WINDOWS><VERSION><MAJOR>` / `<BUILD>`
/// (Windows 10 ends at 1904x, Windows 11 starts at 22000; avoids misclassifying Windows Server
/// builds as desktop Windows), with a fallback to image name / display name / description.
pub fn detect_iso_os_from_images(imgs: &[IsoEdition]) -> Option<DetectedIsoOs> {
    let client = |i: &&IsoEdition| !i.has_text("server");
    if imgs.iter().filter(client).any(|i| {
        matches!((i.version_major, i.version_build), (Some(10), Some(b)) if b >= 22000)
            || matches!(i.version_major, Some(m) if m > 10)
    }) {
        return Some(DetectedIsoOs::Windows11);
    }
    if imgs.iter().filter(client).any(|i| matches!((i.version_major, i.version_build), (Some(10), Some(b)) if (10240..20000).contains(&b))) {
        return Some(DetectedIsoOs::Windows10);
    }
    if imgs.iter().any(|i| i.has_text("windows 11")) {
        Some(DetectedIsoOs::Windows11)
    } else if imgs.iter().any(|i| i.has_text("windows 10")) {
        Some(DetectedIsoOs::Windows10)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wim_xml_editions_dedups_languages_and_detects_os() {
        let sample = r#"<WIM><IMAGE INDEX="1"><NAME>Windows 11 Home</NAME><WINDOWS><ARCH>9</ARCH><EDITIONID>Core</EDITIONID><VERSION><MAJOR>10</MAJOR><BUILD>26100</BUILD></VERSION><LANGUAGES><LANGUAGE>de-DE</LANGUAGE><LANGUAGE>DE-de</LANGUAGE></LANGUAGES></WINDOWS></IMAGE><IMAGE INDEX="6"><NAME>Windows 11 Pro</NAME><WINDOWS><ARCH>9</ARCH><EDITIONID>Professional</EDITIONID><VERSION><MAJOR>10</MAJOR><BUILD>26100</BUILD></VERSION><LANGUAGES><LANGUAGE>de-DE</LANGUAGE></LANGUAGES></WINDOWS></IMAGE></WIM>"#;
        let imgs = parse_wim_xml(sample).expect("WIM XML should parse");
        assert_eq!(imgs.len(), 2);
        assert_eq!(imgs[0].index, 1);
        assert_eq!(imgs[0].name, "Windows 11 Home");
        assert_eq!(imgs[0].architecture.as_deref(), Some("x64"));
        assert_eq!(imgs[0].version_major, Some(10));
        assert_eq!(imgs[0].version_build, Some(26100));
        assert_eq!(imgs[0].languages.len(), 1);
        assert_eq!(imgs[1].index, 6);
        assert_eq!(imgs[1].edition_id, "Professional");
        assert_eq!(
            detect_iso_os_from_images(&imgs),
            Some(DetectedIsoOs::Windows11)
        );
    }

    #[test]
    fn detects_win11_by_build_number_and_does_not_misclassify_server() {
        let cases = [
            (
                r#"<WIM><IMAGE INDEX="1"><NAME>Custom</NAME><WINDOWS><VERSION><MAJOR>10</MAJOR><BUILD>22621</BUILD></VERSION></WINDOWS></IMAGE></WIM>"#,
                Some(DetectedIsoOs::Windows11),
            ),
            (
                r#"<WIM><IMAGE INDEX="1"><NAME>LTSC</NAME><WINDOWS><VERSION><MAJOR>10</MAJOR><BUILD>19045</BUILD></VERSION></WINDOWS></IMAGE></WIM>"#,
                Some(DetectedIsoOs::Windows10),
            ),
            // Windows Server images (2019 build 17763, 2022 build 20348) must NOT be classified as Win10/11.
            (
                r#"<WIM><IMAGE INDEX="1"><NAME>Windows Server 2022 Standard</NAME><WINDOWS><VERSION><MAJOR>10</MAJOR><BUILD>20348</BUILD></VERSION></WINDOWS></IMAGE></WIM>"#,
                None,
            ),
            (
                r#"<WIM><IMAGE INDEX="1"><NAME>Windows Server 2019 Standard</NAME><WINDOWS><VERSION><MAJOR>10</MAJOR><BUILD>17763</BUILD></VERSION></WINDOWS></IMAGE></WIM>"#,
                None,
            ),
        ];
        for (xml, expected) in cases {
            let imgs = parse_wim_xml(xml).unwrap();
            assert_eq!(detect_iso_os_from_images(&imgs), expected);
        }
    }

    #[test]
    fn falls_back_to_display_name_or_description_when_name_missing() {
        let fb = parse_wim_xml(r#"<WIM><IMAGE INDEX="1"><DISPLAYNAME>Windows 11 Pro (Display)</DISPLAYNAME><WINDOWS><EDITIONID>Professional</EDITIONID></WINDOWS></IMAGE><IMAGE INDEX="2"><DESCRIPTION>Windows 10 Home (Desc)</DESCRIPTION><WINDOWS><EDITIONID>Core</EDITIONID></WINDOWS></IMAGE></WIM>"#).unwrap();
        assert_eq!(fb[0].name, "Windows 11 Pro (Display)");
        assert_eq!(fb[1].name, "Windows 10 Home (Desc)");
        assert_eq!(
            detect_iso_os_from_images(&fb),
            Some(DetectedIsoOs::Windows11)
        );
    }
}

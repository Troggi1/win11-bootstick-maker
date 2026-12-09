use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use quick_xml::events::Event;
use quick_xml::Reader;

use crate::error::{BootstickError, Result};

/// OS family detected inside an inspected Windows ISO image (includes `Windows10` so we can
/// cleanly detect and reject unsupported Windows 10 ISOs with an explicit message).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedIsoOs {
    Windows11,
    Windows10,
}

const WIM_MAGIC: &[u8; 8] = b"MSWIM\0\0\0";
const XML_RESHDR_OFFSET: usize = 72;
const RESHDR_FLAG_COMPRESSED: u8 = 0x04;
const MAX_XML_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WimImageInfo {
    pub index: u32,
    pub name: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub edition_id: String,
    pub architecture: Option<String>,
    pub languages: Vec<String>,
    pub version_major: Option<u32>,
    pub version_build: Option<u32>,
}

/// Reads Windows edition & language metadata directly from the binary WIM/ESD header
/// (documented Microsoft WIM format: XML resource header at byte 72, UTF-16LE XML payload).
/// Works instantly WITHOUT `dism.exe` and WITHOUT Administrator privileges!
pub fn read_wim_images(path: &Path) -> Result<Vec<WimImageInfo>> {
    let mut file = File::open(path)?;
    let mut header = [0u8; 208];
    file.read_exact(&mut header)?;

    if &header[..8] != WIM_MAGIC {
        return Err(BootstickError::IsoInvalid(
            "File does not have a valid WIM/ESD header (MSWIM).".into(),
        ));
    }

    let reshdr = &header[XML_RESHDR_OFFSET..XML_RESHDR_OFFSET + 24];
    let mut size_bytes = [0u8; 8];
    size_bytes[..7].copy_from_slice(&reshdr[..7]);
    let xml_size = u64::from_le_bytes(size_bytes);
    let flags = reshdr[7];
    let xml_offset = u64::from_le_bytes(
        reshdr[8..16]
            .try_into()
            .map_err(|_| BootstickError::IsoInvalid("Invalid WIM offset".into()))?,
    );

    if (flags & RESHDR_FLAG_COMPRESSED) != 0 {
        return Err(BootstickError::IsoInvalid(
            "WIM XML metadata is compressed.".into(),
        ));
    }
    if xml_size == 0 || xml_size > MAX_XML_BYTES {
        return Err(BootstickError::IsoInvalid(format!(
            "Implausible WIM XML size ({xml_size} bytes)."
        )));
    }

    file.seek(SeekFrom::Start(xml_offset))?;
    let mut raw = vec![0u8; xml_size as usize];
    file.read_exact(&mut raw)?;

    let units: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .collect();
    let xml = String::from_utf16_lossy(&units)
        .trim_start_matches('\u{feff}')
        .to_string();

    parse_wim_xml(&xml)
}

pub fn parse_wim_xml(xml: &str) -> Result<Vec<WimImageInfo>> {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut images = Vec::new();
    let mut current: Option<WimImageInfo> = None;
    let mut path: Vec<String> = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_ascii_uppercase();
                if tag == "IMAGE" && path.last().map(String::as_str) == Some("WIM") {
                    let mut index = 0u32;
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref().eq_ignore_ascii_case(b"INDEX") {
                            if let Ok(val) = attr.unescape_value() {
                                index = val.trim().parse::<u32>().unwrap_or(0);
                            }
                        }
                    }
                    current = Some(WimImageInfo {
                        index,
                        name: String::new(),
                        display_name: None,
                        description: None,
                        edition_id: String::new(),
                        architecture: None,
                        languages: Vec::new(),
                        version_major: None,
                        version_build: None,
                    });
                }
                path.push(tag);
            }
            Ok(Event::End(_)) => {
                if path.pop().as_deref() == Some("IMAGE")
                    && path.last().map(String::as_str) == Some("WIM")
                {
                    if let Some(mut img) = current.take() {
                        if img.name.is_empty() {
                            if let Some(ref dn) = img.display_name {
                                img.name = dn.clone();
                            } else if let Some(ref desc) = img.description {
                                img.name = desc.clone();
                            } else if !img.edition_id.is_empty() {
                                img.name = img.edition_id.clone();
                            }
                        }
                        images.push(img);
                    }
                }
            }
            Ok(Event::Text(t)) => {
                let text = t
                    .unescape()
                    .map(|c| c.trim().to_string())
                    .unwrap_or_default();
                if !text.is_empty() {
                    if let Some(img) = current.as_mut() {
                        let tail: Vec<&str> =
                            path.iter().rev().take(3).map(String::as_str).collect();
                        match tail.as_slice() {
                            ["NAME", "IMAGE", ..] => img.name = text,
                            ["DISPLAYNAME", "IMAGE", ..] => img.display_name = Some(text),
                            ["DESCRIPTION", "IMAGE", ..] => img.description = Some(text),
                            ["EDITIONID", "WINDOWS", ..] => img.edition_id = text,
                            ["ARCH", "WINDOWS", ..] => {
                                img.architecture = Some(match text.as_str() {
                                    "9" => "x64".into(),
                                    "12" => "arm64".into(),
                                    "0" => "x86".into(),
                                    other => other.into(),
                                });
                            }
                            ["MAJOR", "VERSION", "WINDOWS"] => {
                                img.version_major = text.parse::<u32>().ok();
                            }
                            ["BUILD", "VERSION", "WINDOWS"] => {
                                img.version_build = text.parse::<u32>().ok();
                            }
                            ["LANGUAGE", "LANGUAGES", ..] if !img.languages.contains(&text) => {
                                img.languages.push(text);
                            }
                            _ => {}
                        }
                    }
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(BootstickError::Xml(format!("WIM XML error: {e}"))),
        }
        buf.clear();
    }

    Ok(images)
}

/// Detects Windows 11 vs. Windows 10 primarily from `<WINDOWS><VERSION><MAJOR>` / `<BUILD>`
/// (Windows 10 ends at 1904x, Windows 11 starts at 22000; avoids misclassifying Windows Server
/// builds as desktop Windows), with a fallback to image name / display name / description.
pub fn detect_iso_os_from_images(images: &[WimImageInfo]) -> Option<DetectedIsoOs> {
    let is_server = |i: &WimImageInfo| {
        i.name.to_lowercase().contains("server")
            || i.display_name
                .as_deref()
                .is_some_and(|s| s.to_lowercase().contains("server"))
            || i.description
                .as_deref()
                .is_some_and(|s| s.to_lowercase().contains("server"))
    };

    if images.iter().any(|i| {
        !is_server(i)
            && (matches!((i.version_major, i.version_build), (Some(10), Some(b)) if b >= 22000)
                || matches!(i.version_major, Some(m) if m > 10))
    }) {
        return Some(DetectedIsoOs::Windows11);
    }

    if images.iter().any(|i| {
        !is_server(i)
            && matches!(
                (i.version_major, i.version_build),
                (Some(10), Some(b)) if (10240..20000).contains(&b)
            )
    }) {
        return Some(DetectedIsoOs::Windows10);
    }

    let text_matches = |needle: &str| {
        images.iter().any(|i| {
            i.name.to_lowercase().contains(needle)
                || i.display_name
                    .as_deref()
                    .is_some_and(|s| s.to_lowercase().contains(needle))
                || i.description
                    .as_deref()
                    .is_some_and(|s| s.to_lowercase().contains(needle))
        })
    };

    if text_matches("windows 11") {
        Some(DetectedIsoOs::Windows11)
    } else if text_matches("windows 10") {
        Some(DetectedIsoOs::Windows10)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wim_xml_editions_and_detects_os() {
        let sample = r#"<WIM><IMAGE INDEX="1"><NAME>Windows 11 Home</NAME><WINDOWS><ARCH>9</ARCH><EDITIONID>Core</EDITIONID><VERSION><MAJOR>10</MAJOR><MINOR>0</MINOR><BUILD>26100</BUILD></VERSION><LANGUAGES><LANGUAGE>de-DE</LANGUAGE></LANGUAGES></WINDOWS></IMAGE><IMAGE INDEX="6"><NAME>Windows 11 Pro</NAME><WINDOWS><ARCH>9</ARCH><EDITIONID>Professional</EDITIONID><VERSION><MAJOR>10</MAJOR><MINOR>0</MINOR><BUILD>26100</BUILD></VERSION><LANGUAGES><LANGUAGE>de-DE</LANGUAGE></LANGUAGES></WINDOWS></IMAGE></WIM>"#;
        let imgs = parse_wim_xml(sample).expect("WIM XML should parse");
        assert_eq!(imgs.len(), 2);
        assert_eq!(imgs[0].index, 1);
        assert_eq!(imgs[0].name, "Windows 11 Home");
        assert_eq!(imgs[0].architecture.as_deref(), Some("x64"));
        assert_eq!(imgs[0].version_major, Some(10));
        assert_eq!(imgs[0].version_build, Some(26100));
        assert_eq!(imgs[1].index, 6);
        assert_eq!(imgs[1].edition_id, "Professional");
        assert_eq!(detect_iso_os_from_images(&imgs), Some(DetectedIsoOs::Windows11));
    }

    #[test]
    fn detects_win11_by_build_number_and_does_not_misclassify_server_2022() {
        let win11_custom = r#"<WIM><IMAGE INDEX="1"><NAME>Custom Enterprise Image</NAME><WINDOWS><VERSION><MAJOR>10</MAJOR><BUILD>22621</BUILD></VERSION></WINDOWS></IMAGE></WIM>"#;
        let imgs11 = parse_wim_xml(win11_custom).unwrap();
        assert_eq!(detect_iso_os_from_images(&imgs11), Some(DetectedIsoOs::Windows11));

        let win10 = r#"<WIM><IMAGE INDEX="1"><NAME>Custom LTSC</NAME><WINDOWS><VERSION><MAJOR>10</MAJOR><BUILD>19045</BUILD></VERSION></WINDOWS></IMAGE></WIM>"#;
        let imgs10 = parse_wim_xml(win10).unwrap();
        assert_eq!(detect_iso_os_from_images(&imgs10), Some(DetectedIsoOs::Windows10));

        // Windows Server images (2019 build 17763, 2022 build 20348) must NOT be classified as Win10/11
        let server2022 = r#"<WIM><IMAGE INDEX="1"><NAME>Windows Server 2022 Standard</NAME><WINDOWS><VERSION><MAJOR>10</MAJOR><BUILD>20348</BUILD></VERSION></WINDOWS></IMAGE></WIM>"#;
        let imgs_srv = parse_wim_xml(server2022).unwrap();
        assert_eq!(detect_iso_os_from_images(&imgs_srv), None);

        let server2019 = r#"<WIM><IMAGE INDEX="1"><NAME>Windows Server 2019 Standard</NAME><WINDOWS><VERSION><MAJOR>10</MAJOR><BUILD>17763</BUILD></VERSION></WINDOWS></IMAGE></WIM>"#;
        let imgs_srv19 = parse_wim_xml(server2019).unwrap();
        assert_eq!(detect_iso_os_from_images(&imgs_srv19), None);
    }

    #[test]
    fn falls_back_to_display_name_or_description_when_name_missing() {
        let sample = r#"<WIM><IMAGE INDEX="1"><DISPLAYNAME>Windows 11 Pro (Display)</DISPLAYNAME><WINDOWS><EDITIONID>Professional</EDITIONID></WINDOWS></IMAGE><IMAGE INDEX="2"><DESCRIPTION>Windows 10 Home (Desc)</DESCRIPTION><WINDOWS><EDITIONID>Core</EDITIONID></WINDOWS></IMAGE></WIM>"#;
        let imgs = parse_wim_xml(sample).unwrap();
        assert_eq!(imgs[0].name, "Windows 11 Pro (Display)");
        assert_eq!(imgs[1].name, "Windows 10 Home (Desc)");
        assert_eq!(detect_iso_os_from_images(&imgs), Some(DetectedIsoOs::Windows11));
    }
}

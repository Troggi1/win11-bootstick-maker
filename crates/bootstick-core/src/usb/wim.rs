use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use quick_xml::events::Event;
use quick_xml::Reader;

use crate::error::{BootstickError, Result};
use crate::model::os::TargetOs;

const WIM_MAGIC: &[u8; 8] = b"MSWIM\0\0\0";
const XML_RESHDR_OFFSET: usize = 72;
const RESHDR_FLAG_COMPRESSED: u8 = 0x04;
const MAX_XML_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WimImageInfo {
    pub index: u32,
    pub name: String,
    pub edition_id: String,
    pub architecture: Option<String>,
    pub languages: Vec<String>,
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
                        edition_id: String::new(),
                        architecture: None,
                        languages: Vec::new(),
                    });
                }
                path.push(tag);
            }
            Ok(Event::End(_)) => {
                if path.pop().as_deref() == Some("IMAGE")
                    && path.last().map(String::as_str) == Some("WIM")
                {
                    if let Some(img) = current.take() {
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
                            ["EDITIONID", "WINDOWS", ..] => img.edition_id = text,
                            ["ARCH", "WINDOWS", ..] => {
                                img.architecture = Some(match text.as_str() {
                                    "9" => "x64".into(),
                                    "12" => "arm64".into(),
                                    "0" => "x86".into(),
                                    other => other.into(),
                                });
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

pub fn detect_target_os_from_images(images: &[WimImageInfo]) -> Option<TargetOs> {
    if images
        .iter()
        .any(|i| i.name.to_lowercase().contains("windows 11"))
    {
        Some(TargetOs::Windows11)
    } else if images
        .iter()
        .any(|i| i.name.to_lowercase().contains("windows 10"))
    {
        Some(TargetOs::Windows10)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wim_xml_editions_and_detects_os() {
        let sample = r#"<WIM><IMAGE INDEX="1"><NAME>Windows 11 Home</NAME><WINDOWS><ARCH>9</ARCH><EDITIONID>Core</EDITIONID><LANGUAGES><LANGUAGE>de-DE</LANGUAGE></LANGUAGES></WINDOWS></IMAGE><IMAGE INDEX="6"><NAME>Windows 11 Pro</NAME><WINDOWS><ARCH>9</ARCH><EDITIONID>Professional</EDITIONID><LANGUAGES><LANGUAGE>de-DE</LANGUAGE></LANGUAGES></WINDOWS></IMAGE></WIM>"#;
        let imgs = parse_wim_xml(sample).expect("WIM XML should parse");
        assert_eq!(imgs.len(), 2);
        assert_eq!(imgs[0].index, 1);
        assert_eq!(imgs[0].name, "Windows 11 Home");
        assert_eq!(imgs[0].architecture.as_deref(), Some("x64"));
        assert_eq!(imgs[1].index, 6);
        assert_eq!(imgs[1].edition_id, "Professional");
        assert_eq!(detect_target_os_from_images(&imgs), Some(TargetOs::Windows11));
    }
}

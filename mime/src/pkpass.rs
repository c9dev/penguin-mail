//! A `.pkpass` file: a zip that holds `pass.json`. Only that member is
//! read, through the zip's central directory, and inflated with a cap on
//! the bytes it produces, since a zip's own sizes can lie.

use std::io::Read;

use flate2::read::DeflateDecoder;
use mailrs_domain::booking::Pass;
use mailrs_domain::booking::pass::{PassField, Style, Transit};
use serde_json::Value;

/// The largest pass file read, in bytes.
pub const MAX_ZIP: usize = 512 * 1024;
/// The most bytes of `pass.json` kept, counted as they are inflated.
const MAX_JSON: usize = 256 * 1024;
const FIELDS: usize = 100;

fn u16_at(bytes: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_le_bytes(
        bytes.get(at..at + 2)?.try_into().ok()?,
    )))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// The bytes of the member `wanted`, or `None`.
fn member(zip: &[u8], wanted: &str) -> Option<Vec<u8>> {
    if zip.len() > MAX_ZIP {
        return None;
    }
    let start = zip.len().saturating_sub(22 + 65_535);
    let end = (0..=zip.len().checked_sub(22)?)
        .rev()
        .find(|&at| at >= start && zip.get(at..at + 4) == Some(&[0x50, 0x4b, 0x05, 0x06]))?;
    let (count, mut at) = (u16_at(zip, end + 10)?, u32_at(zip, end + 16)?);
    for _ in 0..count.min(1_000) {
        if zip.get(at..at + 4)? != [0x50, 0x4b, 0x01, 0x02] {
            return None;
        }
        let (method, size) = (u16_at(zip, at + 10)?, u32_at(zip, at + 20)?);
        let (name_len, extra, comment) = (
            u16_at(zip, at + 28)?,
            u16_at(zip, at + 30)?,
            u16_at(zip, at + 32)?,
        );
        let local = u32_at(zip, at + 42)?;
        let name = zip.get(at + 46..at + 46 + name_len)?;
        at += 46 + name_len + extra + comment;
        if name != wanted.as_bytes() {
            continue;
        }
        if zip.get(local..local + 4)? != [0x50, 0x4b, 0x03, 0x04] {
            return None;
        }
        let data = local + 30 + u16_at(zip, local + 26)? + u16_at(zip, local + 28)?;
        let packed = zip.get(data..data.checked_add(size)?)?;
        let mut out = Vec::new();
        let read = match method {
            0 => packed.take(MAX_JSON as u64 + 1).read_to_end(&mut out),
            8 => DeflateDecoder::new(packed)
                .take(MAX_JSON as u64 + 1)
                .read_to_end(&mut out),
            _ => return None,
        };
        return (read.is_ok() && out.len() <= MAX_JSON).then_some(out);
    }
    None
}

fn text(value: &Value) -> String {
    let text = match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    text.chars().take(200).collect()
}

/// Reads a pass: `pass.json` of a boarding pass, an event ticket or a
/// generic pass.
pub fn read(zip: &[u8]) -> Option<Pass> {
    let json: Value = serde_json::from_slice(&member(zip, "pass.json")?).ok()?;
    let (style, body) = [
        ("boardingPass", Style::BoardingPass),
        ("eventTicket", Style::EventTicket),
        ("generic", Style::Generic),
    ]
    .into_iter()
    .find_map(|(key, style)| Some((style, json.get(key)?)))?;
    let transit = match body.get("transitType").and_then(Value::as_str) {
        Some("PKTransitTypeAir") => Transit::Air,
        Some("PKTransitTypeTrain") => Transit::Train,
        Some("PKTransitTypeBus") => Transit::Bus,
        Some("PKTransitTypeBoat") => Transit::Boat,
        _ => Transit::Other,
    };
    let fields = [
        "headerFields",
        "primaryFields",
        "secondaryFields",
        "auxiliaryFields",
        "backFields",
    ]
    .iter()
    .filter_map(|group| body.get(group)?.as_array())
    .flatten()
    .take(FIELDS)
    .map(|field| PassField {
        key: text(&field["key"]),
        label: text(&field["label"]),
        value: text(&field["value"]),
    })
    .collect();
    let barcode = json
        .get("barcodes")
        .and_then(|b| b.get(0))
        .or_else(|| json.get("barcode"));
    let token = barcode.and_then(|b| {
        let qr = b.get("format")?.as_str()?.contains("QR");
        let message = b.get("message")?.as_str()?;
        (qr && message.len() <= 2_048).then(|| format!("qrCode:{message}"))
    });
    Some(Pass {
        style,
        transit,
        organization: text(&json["organizationName"]),
        description: text(&json["description"]),
        serial: text(&json["serialNumber"]),
        relevant: json.get("relevantDate").map(text).filter(|d| !d.is_empty()),
        token,
        fields,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A one-member zip with `data` stored (method 0) or deflated (8), the
    /// sizes the central directory declares given by the caller.
    fn zip(name: &str, packed: &[u8], method: u16, declared: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let local = out.len() as u32;
        out.extend([0x50, 0x4b, 0x03, 0x04, 20, 0, 0, 0]);
        out.extend(method.to_le_bytes());
        out.extend([0; 8]);
        out.extend((packed.len() as u32).to_le_bytes());
        out.extend(declared.to_le_bytes());
        out.extend((name.len() as u16).to_le_bytes());
        out.extend([0, 0]);
        out.extend(name.as_bytes());
        out.extend(packed);
        let directory = out.len() as u32;
        out.extend([0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0, 0, 0]);
        out.extend(method.to_le_bytes());
        out.extend([0; 8]);
        out.extend((packed.len() as u32).to_le_bytes());
        out.extend(declared.to_le_bytes());
        out.extend((name.len() as u16).to_le_bytes());
        out.extend([0; 12]);
        out.extend(local.to_le_bytes());
        out.extend(name.as_bytes());
        let size = out.len() as u32 - directory;
        out.extend([0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0, 1, 0, 1, 0]);
        out.extend(size.to_le_bytes());
        out.extend(directory.to_le_bytes());
        out.extend([0, 0]);
        out
    }

    fn deflate(data: &[u8]) -> Vec<u8> {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    const PASS: &str = r#"{"organizationName":"TAP Air Portugal","description":"Boarding pass","serialNumber":"S1",
        "relevantDate":"2026-10-15T07:05+01:00","barcodes":[{"format":"PKBarcodeFormatQR","message":"M1REYES"}],
        "boardingPass":{"transitType":"PKTransitTypeAir","primaryFields":[{"key":"origin","label":"Lisbon","value":"LIS"}],
        "auxiliaryFields":[{"key":"gate","label":"Gate","value":12}]}}"#;

    #[test]
    fn a_stored_and_a_deflated_pass_both_read() {
        for (packed, method) in [(PASS.as_bytes().to_vec(), 0), (deflate(PASS.as_bytes()), 8)] {
            let pass = read(&zip("pass.json", &packed, method, PASS.len() as u32)).expect("a pass");
            assert_eq!(pass.style, Style::BoardingPass);
            assert_eq!(pass.transit, Transit::Air);
            assert_eq!(pass.find(&["gate"]), Some("12"));
            assert_eq!(pass.token.as_deref(), Some("qrCode:M1REYES"));
        }
    }

    #[test]
    fn a_zip_without_a_pass_or_with_a_lying_size_gives_nothing() {
        assert!(read(&zip("other.json", PASS.as_bytes(), 0, PASS.len() as u32)).is_none());
        assert!(read(b"not a zip at all").is_none());
        // The directory says 1,024 bytes; the deflate stream inflates to 2 MB.
        let bomb = deflate(&vec![b' '; 2_000_000]);
        assert!(bomb.len() < MAX_ZIP);
        assert!(read(&zip("pass.json", &bomb, 8, 1024)).is_none());
    }
}

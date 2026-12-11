//! A `.pkpass` file read down to what the mapping needs. `mailrs_mime`
//! unzips and parses `pass.json`; the reading of its fields is here, so
//! it is a plain function with tests.

/// One field of a pass: its key, its label and its value as text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PassField {
    pub key: String,
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    BoardingPass,
    EventTicket,
    Generic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transit {
    Air,
    Train,
    Bus,
    Boat,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pass {
    pub style: Style,
    pub transit: Transit,
    pub organization: String,
    pub description: String,
    pub serial: String,
    /// W3C date and time, as `relevantDate` gives it.
    pub relevant: Option<String>,
    /// The barcode as `qrCode:...` when it is a QR code.
    pub token: Option<String>,
    pub fields: Vec<PassField>,
}

impl Pass {
    /// The value of the first field whose key or label contains one of
    /// `words`, in lower case.
    pub fn find(&self, words: &[&str]) -> Option<&str> {
        self.fields.iter().find_map(|field| {
            let key = field.key.to_lowercase();
            let label = field.label.to_lowercase();
            let hit = words.iter().any(|w| key.contains(w) || label.contains(w));
            (hit && !field.value.trim().is_empty()).then_some(field.value.trim())
        })
    }
}

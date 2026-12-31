//! Splitting an mbox file into its messages, as a stream that holds one
//! message at a time.

use std::io::{self, BufRead};

/// The longest run of bytes taken from the input at once. A longer line
/// arrives in pieces, so a file without line breaks costs no more memory
/// than any other.
const PIECE: usize = 64 * 1024;
/// The most read ahead to decide whether a `From ` line opens a message.
const AHEAD: usize = 256 * 1024;

/// One thing found in the file.
#[derive(Debug, PartialEq, Eq)]
pub enum Entry {
    /// A message, with the `From ` quoting undone.
    Message(Vec<u8>),
    /// A message over the ceiling, passed over.
    TooLarge,
    /// Bytes before the first separator, or a separator with nothing after it.
    NotMail,
}

/// Reads an mbox. A `From ` line opens a message at the start of the file,
/// or after a blank line when two header lines follow it.
pub struct Reader<R> {
    input: R,
    most: usize,
    /// The message being gathered, and whether it went over `most`.
    message: Vec<u8>,
    over: bool,
    /// A message is open, or else bytes that belong to none were seen.
    open: bool,
    stray: bool,
    /// The next piece starts a line.
    line_start: bool,
    blank_before: bool,
    first: bool,
    done: bool,
    /// A piece read while looking ahead, to be read again.
    again: Option<Vec<u8>>,
    /// The start of the next message, read while looking ahead.
    ahead: Option<Vec<u8>>,
    /// Lines end in a CR alone, as some old Mac programs wrote them. Set by
    /// the first bytes of the file.
    cr_only: Option<bool>,
}

impl<R: BufRead> Reader<R> {
    pub fn new(input: R) -> Self {
        Self::with_ceiling(input, crate::mail_file::MOST_BYTES as usize)
    }

    pub fn with_ceiling(input: R, most: usize) -> Self {
        Reader {
            input,
            most,
            message: Vec::new(),
            over: false,
            open: false,
            stray: false,
            line_start: true,
            blank_before: true,
            first: true,
            done: false,
            again: None,
            ahead: None,
            cr_only: None,
        }
    }

    /// The next entry, or `None` at the end. After an error there is nothing
    /// more to read.
    #[expect(clippy::should_implement_trait, reason = "an error ends it")]
    pub fn next(&mut self) -> io::Result<Option<Entry>> {
        if self.done {
            return Ok(None);
        }
        let entry = self.read_entry();
        if !matches!(entry, Ok(Some(_))) {
            self.done = true;
        }
        entry
    }

    fn read_entry(&mut self) -> io::Result<Option<Entry>> {
        if let Some(start) = self.ahead.take() {
            self.open = true;
            self.push(&start);
        }
        loop {
            let Some(piece) = self.piece()? else {
                return Ok(self.finish());
            };
            let line_start = self.line_start;
            self.line_start = piece.ends_with(b"\n");
            let first = std::mem::replace(&mut self.first, false);
            if line_start && self.blank_before && piece.starts_with(b"From ") {
                if let Some(start) = self.separator(&piece, first)? {
                    let before = self.finish();
                    if before.is_some() {
                        self.ahead = Some(start);
                        return Ok(before);
                    }
                    self.open = true;
                    self.push(&start);
                }
                continue;
            }
            let blank = line_start && (piece == b"\n" || piece == b"\r\n");
            if line_start || piece.ends_with(b"\n") {
                self.blank_before = blank;
            }
            if !self.open {
                self.stray |= !blank;
                continue;
            }
            let quoted = line_start
                && piece.first() == Some(&b'>')
                && piece
                    .iter()
                    .position(|b| *b != b'>')
                    .is_some_and(|at| piece[at..].starts_with(b"From "));
            self.push(if quoted { &piece[1..] } else { &piece });
        }
    }

    /// Reads on from a `From ` line to see whether it opens a message. When
    /// it does, the header lines read on the way come back. When it does
    /// not, it joins the message around it. The first line of a file needs
    /// no proof.
    fn separator(&mut self, from: &[u8], first: bool) -> io::Result<Option<Vec<u8>>> {
        let mut line = from.to_vec();
        self.rest_of_line(&mut line)?;
        // No mail program writes a `From ` line this long, and keeping it in
        // the message before would push that one over the ceiling.
        if !self.line_start {
            while !self.line_start {
                let Some(piece) = self.piece()? else { break };
                self.line_start = piece.ends_with(b"\n");
            }
            self.blank_before = false;
            return Ok(Some(Vec::new()));
        }
        let after_from = line.len();
        let mut headers = 0;
        while !first && headers < 2 {
            let Some(piece) = self.piece()? else {
                // A file cut short may end inside a header block.
                if headers == 0 {
                    return Ok(self.body_after_all(&line));
                }
                break;
            };
            if header_line(&piece) {
                headers += 1;
            } else if headers == 0 || !matches!(piece.first(), Some(b' ' | b'\t')) {
                self.again = Some(piece);
                return Ok(self.body_after_all(&line));
            }
            self.line_start = piece.ends_with(b"\n");
            line.extend_from_slice(&piece);
            self.rest_of_line(&mut line)?;
            // A header this long still starts a message: joined to the one
            // before, it could take that one over the ceiling with it.
            if line.len() > AHEAD {
                break;
            }
        }
        self.blank_before = false;
        Ok(Some(line.split_off(after_from)))
    }

    /// What was read ahead was body text: keep it where it was.
    fn body_after_all(&mut self, lines: &[u8]) -> Option<Vec<u8>> {
        self.blank_before = false;
        if self.open {
            self.push(lines);
        } else {
            self.stray = true;
        }
        None
    }

    fn rest_of_line(&mut self, line: &mut Vec<u8>) -> io::Result<()> {
        while !self.line_start && line.len() <= AHEAD {
            let Some(piece) = self.piece()? else { break };
            self.line_start = piece.ends_with(b"\n");
            line.extend_from_slice(&piece);
        }
        Ok(())
    }

    /// Up to the next line break, or [`PIECE`] bytes.
    fn piece(&mut self) -> io::Result<Option<Vec<u8>>> {
        if let Some(piece) = self.again.take() {
            return Ok(Some(piece));
        }
        let mut piece = Vec::new();
        while piece.len() < PIECE {
            let held = match self.input.fill_buf() {
                Ok(held) => held,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            };
            if held.is_empty() {
                break;
            }
            let cr_only = *self
                .cr_only
                .get_or_insert_with(|| !held.contains(&b'\n') && held.contains(&b'\r'));
            let held = &held[..held.len().min(PIECE - piece.len())];
            let end = held
                .iter()
                .position(|b| *b == b'\n' || cr_only && *b == b'\r');
            let take = end.map_or(held.len(), |at| at + 1);
            piece.extend_from_slice(&held[..take]);
            if cr_only && end.is_some() {
                piece.pop();
                piece.push(b'\n');
            }
            self.input.consume(take);
            if end.is_some() {
                break;
            }
        }
        Ok((!piece.is_empty()).then_some(piece))
    }

    fn push(&mut self, bytes: &[u8]) {
        // Two bytes over, for the blank line that `finish` takes off.
        if self.over || self.message.len() + bytes.len() > self.most.saturating_add(2) {
            self.over = true;
            self.message = Vec::new();
        } else {
            self.message.extend_from_slice(bytes);
        }
    }

    /// The message gathered so far, without the blank line that parts it
    /// from the next one.
    fn finish(&mut self) -> Option<Entry> {
        if !std::mem::take(&mut self.open) {
            return std::mem::take(&mut self.stray).then_some(Entry::NotMail);
        }
        let mut message = std::mem::take(&mut self.message);
        if message.ends_with(b"\n\r\n") {
            message.truncate(message.len() - 2);
        } else if message.ends_with(b"\n\n") {
            message.pop();
        }
        Some(
            if std::mem::take(&mut self.over) || message.len() > self.most {
                Entry::TooLarge
            } else if message.is_empty() {
                Entry::NotMail
            } else {
                Entry::Message(message)
            },
        )
    }
}

/// Whether `line` starts a header: a name of printable characters, then `:`.
pub(super) fn header_line(line: &[u8]) -> bool {
    line.iter()
        .position(|b| !(33..=126).contains(b) || *b == b':')
        .is_some_and(|at| at > 0 && line[at] == b':')
}

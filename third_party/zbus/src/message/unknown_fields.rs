// SPDX-License-Identifier: Apache-2.0

//! Sash's addition to zbus 5.19.0 (RUSTSEC-2026-0724; see third_party/README.md).
//!
//! The D-Bus specification asks for header fields with an unknown code to be ignored; zbus 5
//! ends the connection on one. They are taken out of a received message here, before anything
//! else reads its header. Their values are only walked over: a value that does not keep to its
//! signature, or runs past the header, is an error, but what it holds is not looked at. zvariant
//! does not walk them, as it refuses values that buses pass on: a handle with no file descriptor,
//! and 32 arrays or structures inside the two that hold the header's fields.

use zvariant::{Endian, Signature, serialized::Format};

use crate::{Error, Result, message::header::MIN_MESSAGE_SIZE, utils::padding_for_8_bytes};

/// The highest code zbus 5 knows (`FieldCode::UnixFDs`).
const LAST_KNOWN: u8 = 9;
/// How deep a value may nest. The specification allows 64 containers in a whole message.
const MAX_DEPTH: u8 = 64;
/// The longest array the specification allows.
const MAX_ARRAY: usize = 64 * 1024 * 1024;

/// Takes the fields with an unknown code out of `bytes`, a whole message whose header is
/// `header_len` bytes long. Returns the length of the header left. Code 0 stays, for the reader of
/// the fields to refuse.
pub(crate) fn remove(bytes: &mut Vec<u8>, header_len: usize, endian: Endian) -> Result<usize> {
    let header = bytes.get(..header_len).ok_or(Error::InvalidField)?;
    let mut walk = Walk {
        bytes: header,
        pos: MIN_MESSAGE_SIZE,
        endian,
    };
    // Made at the first unknown field: most messages have none.
    let mut kept: Option<Vec<u8>> = None;
    while walk.pos < header_len {
        let before = walk.pos;
        walk.pad(8)?;
        let start = walk.pos;
        let code = walk.take(1)?[0];
        walk.variant(0)?;
        if code > LAST_KNOWN {
            kept.get_or_insert_with(|| header[..before].to_vec());
        } else if let Some(kept) = &mut kept {
            kept.resize(kept.len().next_multiple_of(8), 0);
            kept.extend_from_slice(&header[start..walk.pos]);
        }
    }
    let Some(mut kept) = kept else {
        return Ok(header_len);
    };

    let left = kept.len();
    let fields_len = (left - MIN_MESSAGE_SIZE) as u32;
    kept[MIN_MESSAGE_SIZE - 4..MIN_MESSAGE_SIZE].copy_from_slice(&match endian {
        Endian::Little => fields_len.to_le_bytes(),
        Endian::Big => fields_len.to_be_bytes(),
    });
    kept.resize(left + padding_for_8_bytes(left), 0);
    let body = header_len + padding_for_8_bytes(header_len);
    kept.extend_from_slice(bytes.get(body..).ok_or(Error::InvalidField)?);
    *bytes = kept;

    Ok(left)
}

/// Walks over values. Positions count from the start of the message, as alignment does.
struct Walk<'b> {
    bytes: &'b [u8],
    pos: usize,
    endian: Endian,
}

impl<'b> Walk<'b> {
    fn take(&mut self, len: usize) -> Result<&'b [u8]> {
        let rest = self.bytes.get(self.pos..).ok_or(Error::InvalidField)?;
        let taken = rest.get(..len).ok_or(Error::InvalidField)?;
        self.pos += len;
        Ok(taken)
    }

    fn zeros(&mut self, len: usize) -> Result<()> {
        if self.take(len)?.iter().any(|b| *b != 0) {
            return Err(Error::InvalidField);
        }
        Ok(())
    }

    fn pad(&mut self, alignment: usize) -> Result<()> {
        self.zeros(self.pos.next_multiple_of(alignment) - self.pos)
    }

    fn u32(&mut self) -> Result<usize> {
        self.pad(4)?;
        Ok(self.endian.read_u32(self.take(4)?) as usize)
    }

    /// A signature, then the one value it names.
    fn variant(&mut self, depth: u8) -> Result<()> {
        let len = self.take(1)?[0] as usize;
        let text = self.take(len)?;
        self.zeros(1)?;
        let signature = Signature::from_bytes(text).map_err(|_| Error::InvalidField)?;
        // Nothing, or several types, are read as `()` or a structure, which are longer.
        if signature.string_len() != len {
            return Err(Error::InvalidField);
        }
        self.value(&signature, depth)
    }

    fn value(&mut self, signature: &Signature, depth: u8) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(Error::InvalidField);
        }
        if let Some(size) = fixed_size(signature) {
            self.pad(size)?;
            self.take(size)?;
            return Ok(());
        }
        match signature {
            Signature::Str | Signature::ObjectPath => {
                let len = self.u32()?;
                self.take(len)?;
                self.zeros(1)
            }
            Signature::Signature => {
                let len = self.take(1)?[0] as usize;
                self.take(len)?;
                self.zeros(1)
            }
            Signature::Variant => self.variant(depth + 1),
            Signature::Array(child) => self.array(&[child.signature()], depth),
            Signature::Dict { key, value } => {
                self.array(&[key.signature(), value.signature()], depth)
            }
            Signature::Structure(fields) => {
                self.pad(8)?;
                for field in fields.iter() {
                    self.value(field, depth + 1)?;
                }
                Ok(())
            }
            // `()`, which takes no bytes, and what other formats have.
            _ => Err(Error::InvalidField),
        }
    }

    /// An array of `element`, or of dict entries when that is a key and a value.
    fn array(&mut self, element: &[&Signature], depth: u8) -> Result<()> {
        let len = self.u32()?;
        let entry = element.len() == 2;
        self.pad(if entry {
            8
        } else {
            element[0].alignment(Format::DBus)
        })?;
        let end = self.pos + len;
        if len > MAX_ARRAY || end > self.bytes.len() {
            return Err(Error::InvalidField);
        }
        // Not one by one: there may be millions.
        if let (false, Some(size)) = (entry, fixed_size(element[0]))
            && len % size == 0
        {
            self.pos = end;
        }
        while self.pos < end {
            if entry {
                self.pad(8)?;
            }
            for signature in element {
                self.value(signature, depth + 1)?;
            }
        }
        if self.pos != end {
            return Err(Error::InvalidField);
        }
        Ok(())
    }
}

/// The size of a value that always takes the same bytes, which is also its alignment.
fn fixed_size(signature: &Signature) -> Option<usize> {
    Some(match signature {
        Signature::U8 => 1,
        Signature::I16 | Signature::U16 => 2,
        Signature::Bool | Signature::I32 | Signature::U32 => 4,
        #[cfg(unix)]
        Signature::Fd => 4,
        Signature::I64 | Signature::U64 | Signature::F64 => 8,
        _ => return None,
    })
}

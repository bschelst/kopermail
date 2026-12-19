// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The errors of the crate. A damaged file gives `Corrupt` or `Crc`, never a panic.

/// What went wrong while reading or writing a .pst.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    /// the file does not start like a pst does
    #[error("not an Outlook data file")]
    NotPst,
    #[error("damaged data file: {0}")]
    Corrupt(&'static str),
    #[error("checksum wrong in {0}")]
    Crc(&'static str),
    #[error("not found in the data file: {0}")]
    NotFound(&'static str),
    /// a value or structure is over a limit, of the spec or of [`crate::OpenOptions`]
    #[error("too large: {0}")]
    TooLarge(&'static str),
    #[error("not supported: {0}")]
    Unsupported(&'static str),
    /// bad input given to the writer
    #[error("invalid input: {0}")]
    Invalid(&'static str),
}

pub type Result<T> = std::result::Result<T, Error>;

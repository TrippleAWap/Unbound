//! Error type for the crate.

use thiserror::Error;

/// Result alias used throughout the crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Every failure this crate can report. Malformed input always maps to an error, never a panic.
#[derive(Debug, Error)]
pub enum Error {
    /// A read went past the end of the available bytes.
    #[error(
        "unexpected end of data at offset {offset} (needed {needed} bytes, {available} available)"
    )]
    UnexpectedEof {
        /// Absolute offset where the read started.
        offset: usize,
        /// Bytes the read needed.
        needed: usize,
        /// Bytes that were left.
        available: usize,
    },
    /// The bundle signature is not one this crate reads.
    #[error("unsupported bundle signature {0:?}")]
    UnsupportedSignature(String),
    /// The archive or serialized-file version is not supported.
    #[error("unsupported {what} version {version}")]
    UnsupportedVersion {
        /// Which structure carries the version.
        what: &'static str,
        /// The version value read from the file.
        version: u32,
    },
    /// The bundle uses UnityCN asset bundle encryption, which isn't supported YET.
    #[error("bundle is encrypted (archive flags {0:#x}); encrypted bundles are not supported YET")]
    Encrypted(u32),
    /// Unknown or unsupported compression type.
    #[error("unsupported compression type {0}")]
    UnsupportedCompression(u32),
    /// A decompressor rejected its input.
    #[error("decompression failed ({kind}): {reason}")]
    Decompression {
        /// Compression scheme in use.
        kind: &'static str,
        /// Decoder message.
        reason: String,
    },
    /// A size, count or offset is outside what the data or the configured limits allow.
    #[error("limit exceeded: {0}")]
    LimitExceeded(String),
    /// A structural invariant of the format does not hold.
    #[error("malformed data: {0}")]
    Malformed(String),
    /// The requested object has no type tree and no fallback layout is implemented.
    #[error("object of class {class_id} has no type tree")]
    NoTypeTree {
        /// Unity ClassID of the object.
        class_id: i32,
    },
    /// A field a typed extractor needs is missing or has an unexpected shape.
    #[error("field {field:?} missing or of wrong type in {class}")]
    MissingField {
        /// Extractor that needed the field.
        class: &'static str,
        /// Field name.
        field: String,
    },
    /// An object reference does not resolve inside the loaded bundle.
    #[error("unresolved object reference (file {file_id}, path {path_id})")]
    UnresolvedPPtr {
        /// `m_FileID` of the reference.
        file_id: i32,
        /// `m_PathID` of the reference.
        path_id: i64,
    },
    /// The object exists but is of a different class than requested.
    #[error("object has class {actual}, expected {expected}")]
    WrongClass {
        /// Expected ClassID.
        expected: i32,
        /// ClassID found.
        actual: i32,
    },
    /// A streamed-resource file (`.resS`) is not present in the bundle.
    #[error("resource {0:?} not found in bundle")]
    ResourceNotFound(String),
    /// Texture format not supported by the decoder.
    #[error("unsupported texture format {0}")]
    UnsupportedTextureFormat(i32),
    /// The texture decoder rejected the data.
    #[error("texture decode failed: {0}")]
    TextureDecode(String),
}

impl Error {
    pub(crate) fn malformed(msg: impl Into<String>) -> Self {
        Error::Malformed(msg.into())
    }

    pub(crate) fn limit(msg: impl Into<String>) -> Self {
        Error::LimitExceeded(msg.into())
    }

    pub(crate) fn missing(class: &'static str, field: &str) -> Self {
        Error::MissingField {
            class,
            field: field.to_owned(),
        }
    }
}

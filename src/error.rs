use std::path::PathBuf;

/// Result of a normalization or transducer operation.
pub type Result<T> = std::result::Result<T, Error>;

/// Errors returned by the normalizer and individual transducers.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("failed to load {}: {source}", path.display())]
    LoadFst {
        path: PathBuf,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Utf8(#[from] std::str::Utf8Error),
    #[error(transparent)]
    FromUtf8(#[from] std::string::FromUtf8Error),
    #[error("NUL is reserved for epsilon")]
    NulInput,
    #[error("transducer output history exceeds the 32-bit node limit")]
    HistoryOverflow,
    #[error("no matching classification")]
    NoClassification,
    #[error("invalid tagged token: {0}")]
    InvalidToken(&'static str),
    #[error("incomplete tagged token")]
    IncompleteToken,
    #[error("field permutation limit exceeded")]
    PermutationLimit,
    #[error("no accepted field ordering")]
    NoVerbalization,
    #[error("postprocessor rejected text")]
    Postprocessing,
}

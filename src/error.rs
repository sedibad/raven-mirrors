use std::io;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("refusing to run as root, pass --allow-root if you mean it")]
    Root,
    #[error("no usable mirror source: {0}")]
    Source(String),
    #[error("no mirrors left after filtering")]
    NoMirrors,
    #[error("all speed tests failed")]
    TestsFailed,
    #[error("no mirror passed verification, nothing was saved")]
    NothingVerified,
    #[error("{0}")]
    Save(String),
    #[error("{0}")]
    Tool(String),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("http client: {0}")]
    Client(#[from] reqwest::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

//! Error type shared by the library, playback engine and database.

use std::fmt;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Db(rusqlite::Error),
    Tag(String),
    Gst(gstreamer::glib::Error),
    GstBool(gstreamer::glib::BoolError),
    Config(String),
    Audio(String),
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "File error: {e}"),
            Self::Db(e) => write!(f, "Database error: {e}"),
            Self::Tag(e) => write!(f, "Tag error: {e}"),
            Self::Gst(e) => write!(f, "Audio error: {e}"),
            Self::GstBool(e) => write!(f, "Audio error: {e}"),
            Self::Config(e) => write!(f, "Configuration error: {e}"),
            Self::Audio(e) => write!(f, "Audio error: {e}"),
            Self::Other(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<rusqlite::Error> for Error {
    fn from(value: rusqlite::Error) -> Self {
        Self::Db(value)
    }
}

impl From<lofty::error::FileParseError> for Error {
    fn from(value: lofty::error::FileParseError) -> Self {
        Self::Tag(value.to_string())
    }
}

impl From<gstreamer::glib::Error> for Error {
    fn from(value: gstreamer::glib::Error) -> Self {
        Self::Gst(value)
    }
}

impl From<gstreamer::glib::BoolError> for Error {
    fn from(value: gstreamer::glib::BoolError) -> Self {
        Self::GstBool(value)
    }
}

impl From<serde_json::Error> for Error {
    fn from(value: serde_json::Error) -> Self {
        Self::Config(value.to_string())
    }
}

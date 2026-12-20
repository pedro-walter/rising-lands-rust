use std::fmt;

#[derive(Debug)]
pub enum Error {
    Cancelled,
    Msg(String),
}

pub type Res<T> = Result<T, Error>;

impl Error {
    pub fn msg(s: impl Into<String>) -> Self {
        Error::Msg(s.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Cancelled => f.write_str("cancelled"),
            Error::Msg(s) => f.write_str(s),
        }
    }
}

macro_rules! from_err {
    ($($t:ty => $what:literal),*) => {$(
        impl From<$t> for Error {
            fn from(e: $t) -> Self {
                Error::Msg(format!(concat!($what, ": {}"), e))
            }
        }
    )*};
}
from_err!(std::io::Error => "file error", ureq::Error => "network error", zip::result::ZipError => "bad zip", image::ImageError => "image error");

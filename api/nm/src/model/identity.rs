//! Names that have a grammar. A value of these types is a valid one, so a caller finds
//! out that a name is none before it can send it.
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Why a text is no such name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidName(String);

impl std::fmt::Display for InvalidName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for InvalidName {}

type Result<T> = std::result::Result<T, InvalidName>;

macro_rules! string_identity {
    ($identity:ty) => {
        impl $identity {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl<'de> Deserialize<'de> for $identity {
            fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                Self::parse(String::deserialize(deserializer)?).map_err(D::Error::custom)
            }
        }

        impl std::str::FromStr for $identity {
            type Err = InvalidName;

            fn from_str(value: &str) -> Result<Self> {
                Self::parse(value.to_string())
            }
        }
    };
}

/// The name of a Wi-Fi network: bytes, which need not be text.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Ssid {
    bytes: Vec<u8>,
    display: String,
}

impl Ssid {
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        if bytes.is_empty() || bytes.len() > 32 {
            let length = bytes.len();
            let message = format!("Wi-Fi SSID must be 1-32 bytes; got {length} bytes");
            return Err(InvalidName(message));
        }
        let display = String::from_utf8_lossy(&bytes).into_owned();
        Ok(Self { bytes, display })
    }

    pub fn from_display(display: String) -> Result<Self> {
        Self::from_bytes(display.into_bytes())
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn as_str(&self) -> &str {
        &self.display
    }
}

impl Serialize for Ssid {
    fn serialize<S: Serializer>(&self, to: S) -> std::result::Result<S::Ok, S::Error> {
        self.bytes.serialize(to)
    }
}

impl<'de> Deserialize<'de> for Ssid {
    fn deserialize<D: Deserializer<'de>>(from: D) -> std::result::Result<Self, D::Error> {
        Self::from_bytes(Vec::deserialize(from)?).map_err(D::Error::custom)
    }
}

impl std::fmt::Display for Ssid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.display)
    }
}

/// The hardware address of an access point, written `02:00:00:00:00:01`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct Bssid(String);

impl Bssid {
    pub fn fits(value: &str) -> bool {
        let separators = value.matches(':').count() + value.matches('-').count();
        separators == 5
            && value
                .split([':', '-'])
                .all(|part| part.len() == 2 && part.chars().all(|ch| ch.is_ascii_hexdigit()))
    }

    pub fn parse(value: String) -> Result<Self> {
        if !Self::fits(&value) {
            let message = format!("invalid BSSID '{value}'; expected six hexadecimal octets");
            return Err(InvalidName(message));
        }
        Ok(Self(value.replace('-', ":").to_ascii_uppercase()))
    }
}

string_identity!(Bssid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct InterfaceName(String);

impl InterfaceName {
    pub fn parse(value: String) -> Result<Self> {
        if value.is_empty()
            || value.len() > 15
            || value
                .chars()
                .any(|character| character.is_whitespace() || matches!(character, '/' | '\0'))
        {
            return Err(InvalidName(format!(
                "invalid network interface name '{value}'"
            )));
        }
        Ok(Self(value))
    }
}

string_identity!(InterfaceName);

/// The path of an object of NetworkManager on D-Bus. It means something only while that
/// NetworkManager runs. The grammar is that of D-Bus, written here because no bus may come
/// with this crate; the daemon tests that both agree.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct NmObjectPath(String);

impl NmObjectPath {
    pub fn parse(value: String) -> Result<Self> {
        let element = |part: &str| {
            let allowed = |it: char| it.is_ascii_alphanumeric() || it == '_';
            !part.is_empty() && part.chars().all(allowed)
        };
        let fits = value == "/"
            || value
                .strip_prefix('/')
                .is_some_and(|rest| rest.split('/').all(element));
        if !fits {
            return Err(InvalidName("Invalid object path".into()));
        }
        Ok(Self(value))
    }
}

string_identity!(NmObjectPath);

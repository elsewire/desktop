use serde::{Deserialize, Deserializer, Serialize};
use std::sync::Arc;
use zeroize::Zeroizing;
pub type Secret = Zeroizing<String>;

// Qt stores exact signed integers. Never alias an out-of-range peer.
fn peer_id<'de, D: Deserializer<'de>>(input: D) -> Result<u64, D::Error> {
    let peer = i64::deserialize(input)?;
    if peer <= 0 {
        return Err(serde::de::Error::custom("invalid account ID"));
    }
    Ok(peer as u64)
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Unlock {
        password: Secret,
    },
    Code {
        origin: String,
        email: String,
    },
    Signup {
        origin: String,
        email: String,
        code: Secret,
        username: String,
        display_name: String,
        password: Secret,
    },
    Login {
        origin: String,
        instance: String,
        email: String,
        password: Secret,
    },
    Totp {
        code: Secret,
    },
    Lookup {
        username: String,
    },
    Send {
        #[serde(deserialize_with = "peer_id")]
        peer: u64,
        text: String,
    },
    Retry {
        request_id: String,
    },
    InitCard {},
    Listen {
        #[serde(deserialize_with = "peer_id")]
        peer: u64,
        contact: bool,
    },
    Dial {
        #[serde(deserialize_with = "peer_id")]
        peer: u64,
    },
    Answer {
        #[serde(deserialize_with = "peer_id")]
        peer: u64,
    },
    Mute {
        #[serde(deserialize_with = "peer_id")]
        peer: u64,
        enabled: bool,
    },
    VoiceStatus {
        #[serde(default)]
        compact: bool,
    },
    Hangup {},
    Pair {
        #[serde(deserialize_with = "peer_id")]
        peer: u64,
        card: String,
    },
    PreferSecret {
        enabled: bool,
    },
    SecretSend {
        #[serde(deserialize_with = "peer_id")]
        peer: u64,
        text: String,
    },
    SecretRetry {
        request_id: String,
    },
    Poll {
        #[serde(default)]
        compact: bool,
    },
    Logout {},
    Lock {},
}

#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    #[default]
    Locked,
    Auth,
    Totp,
    Chat,
}

// Only display data belongs here. Account snapshots are private to the engine.
#[derive(Clone, Default, PartialEq, Eq, Serialize)]
pub struct View {
    pub screen: Screen,
    pub own_id: Option<u64>,
    pub username: String,
    pub me: String,
    pub expires_at_ms: Option<i64>,
    pub peers: Arc<[Peer]>,
    pub messages: Arc<[Message]>,
    pub selected: Option<u64>,
    pub notice: String,
    pub error: String,
    pub queued: bool,
    pub can_discard: bool,
    pub secret: SecretView,
    pub voice: Option<crate::voice::Status>,
}
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Peer {
    pub id: u64,
    pub username: String,
    pub display_name: String,
}
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Message {
    pub peer: u64,
    pub outgoing: bool,
    pub text: String,
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_at_ms: Option<i64>,
    pub status: String,
}

#[derive(Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct SecretView {
    pub card: String,
    pub enabled: bool,
    pub peers: Vec<u64>,
    pub messages: Arc<[Message]>,
}

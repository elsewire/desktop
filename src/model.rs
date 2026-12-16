use std::sync::Arc;
use zeroize::Zeroizing;
pub type Secret = Zeroizing<String>;

pub enum Action {
    Unlock(Secret),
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
    Totp(Secret),
    Lookup(String),
    Send {
        peer: u64,
        text: String,
    },
    Retry(String),
    Poll,
    Logout,
    Lock,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub enum Screen {
    #[default]
    Locked,
    Auth,
    Totp,
    Chat,
}

#[derive(Clone, Default)]
pub struct View {
    pub screen: Screen,
    pub me: String,
    // Unchanged polls share the last projection with the UI.
    pub peers: Arc<[Peer]>,
    pub messages: Arc<[Message]>,
    pub selected: Option<u64>,
    pub notice: String,
    pub error: String,
    pub queued: bool,
    pub can_discard: bool,
}
#[derive(Clone)]
pub struct Peer {
    pub id: u64,
    pub username: String,
    pub display_name: String,
}
#[derive(Clone)]
pub struct Message {
    pub peer: u64,
    pub outgoing: bool,
    pub text: String,
    pub request_id: String,
    pub status: String,
}

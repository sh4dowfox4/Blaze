//! Who the game is started for.

use stl_auth::Session;

pub(crate) struct Player {
    pub name: String,
    pub uuid: String,
    pub token: String,
    /// Forces Mojang's demo mode.
    pub demo: bool,
}

impl Player {
    /// An account whose ownership was verified: the full game.
    pub fn owner(session: &Session) -> Self {
        Self {
            name: session.name().into(),
            uuid: session.uuid().into(),
            token: session.access_token().into(),
            demo: false,
        }
    }

    /// Developer test without an account. Ownership is unknown, so this is
    /// always the demo.
    #[cfg(feature = "test-launch")]
    pub fn demo(nickname: &str) -> anyhow::Result<Self> {
        let valid = (3..=16).contains(&nickname.len())
            && nickname
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if !valid {
            anyhow::bail!("A nickname is 3 to 16 letters, digits or underscores.");
        }
        Ok(Self {
            name: nickname.into(),
            uuid: stl_fetch::sha1_bytes(nickname.as_bytes())[..32].into(),
            token: "0".into(),
            demo: true,
        })
    }
}

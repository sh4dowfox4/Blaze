#[derive(Clone, Debug)]
pub struct AuthEndpoints {
    pub device_code: String,
    pub token: String,
    pub xbox: String,
    pub xsts: String,
    /// Base URL of the Minecraft services API.
    pub minecraft: String,
}

impl Default for AuthEndpoints {
    fn default() -> Self {
        let microsoft = "https://login.live.com/oauth20";
        Self {
            device_code: format!("{microsoft}_connect.srf"),
            token: format!("{microsoft}_token.srf"),
            xbox: "https://user.auth.xboxlive.com/user/authenticate".into(),
            xsts: "https://xsts.auth.xboxlive.com/xsts/authorize".into(),
            minecraft: "https://api.minecraftservices.com".into(),
        }
    }
}

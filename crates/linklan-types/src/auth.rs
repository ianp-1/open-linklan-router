use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenScope {
    #[default]
    Admin,
    ReadOnly,
}

impl TokenScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::ReadOnly => "read_only",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthPasswordRequest {
    pub password: String,
    #[serde(default)]
    pub remember_me: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthSetupResponse {
    pub setup_complete: bool,
    pub user: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthSessionResponse {
    pub authenticated: bool,
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateAuthTokenRequest {
    pub label: String,
    #[serde(default)]
    pub expires_in_days: Option<u64>,
    #[serde(default)]
    pub scope: Option<TokenScope>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthTokenSummary {
    pub id: String,
    pub label: String,
    pub token_prefix: String,
    #[serde(default)]
    pub scope: TokenScope,
    pub created_at: String,
    pub expires_at: Option<String>,
    pub last_used_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthTokenListResponse {
    pub tokens: Vec<AuthTokenSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthTokenCreatedResponse {
    pub id: String,
    pub label: String,
    pub token: String,
    pub qr_payload: String,
    #[serde(default)]
    pub scope: TokenScope,
    pub created_at: String,
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthTokenRevokedResponse {
    pub id: String,
    pub revoked: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_scope_serde_and_backwards_compat_defaults_to_admin() {
        assert_eq!(TokenScope::default(), TokenScope::Admin);
        assert_eq!(
            serde_json::to_string(&TokenScope::Admin).unwrap(),
            "\"admin\""
        );
        assert_eq!(
            serde_json::to_string(&TokenScope::ReadOnly).unwrap(),
            "\"read_only\""
        );
        assert_eq!(
            serde_json::from_str::<TokenScope>("\"read_only\"").unwrap(),
            TokenScope::ReadOnly
        );

        let legacy_summary: AuthTokenSummary = serde_json::from_value(serde_json::json!({
            "id": "tok_legacy",
            "label": "Old Client",
            "token_prefix": "llk_legacy01",
            "created_at": "2026-12-17T08:15:00.125Z",
            "expires_at": null,
            "last_used_at": null
        }))
        .unwrap();
        assert_eq!(legacy_summary.scope, TokenScope::Admin);

        let req_default: CreateAuthTokenRequest =
            serde_json::from_str(r#"{"label":"cli"}"#).unwrap();
        assert_eq!(req_default.scope, None);

        let req_ro: CreateAuthTokenRequest =
            serde_json::from_str(r#"{"label":"cli-ro","scope":"read_only"}"#).unwrap();
        assert_eq!(req_ro.scope, Some(TokenScope::ReadOnly));

        let revoked = AuthTokenRevokedResponse {
            id: "tok_01".into(),
            revoked: true,
        };
        let decoded: AuthTokenRevokedResponse =
            serde_json::from_str(&serde_json::to_string(&revoked).unwrap()).unwrap();
        assert_eq!(decoded, revoked);
    }

    #[test]
    fn auth_password_request_defaults_remember_me_to_false() {
        let omitted: AuthPasswordRequest =
            serde_json::from_str(r#"{"password":"router-pass-123"}"#).unwrap();
        assert_eq!(omitted.password, "router-pass-123");
        assert!(!omitted.remember_me);

        let explicit_false: AuthPasswordRequest =
            serde_json::from_str(r#"{"password":"router-pass-123","remember_me":false}"#).unwrap();
        assert!(!explicit_false.remember_me);

        let remembered: AuthPasswordRequest =
            serde_json::from_str(r#"{"password":"router-pass-123","remember_me":true}"#).unwrap();
        assert_eq!(remembered.password, "router-pass-123");
        assert!(remembered.remember_me);
    }
}

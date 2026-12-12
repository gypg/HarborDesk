use crate::{
    config::Config,
    crypto,
    strict_json::{self, text},
    Error, Result,
};
use serde_json::Value;
use std::collections::BTreeMap;
use zeroize::Zeroize;

pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char)
        } else {
            out.push_str(&format!("%{b:02X}"))
        }
    }
    out
}
pub fn decode(s: &str) -> Result<String> {
    let mut v = Vec::new();
    let mut i = 0;
    let b = s.as_bytes();
    while i < b.len() {
        if b[i] == b'%' {
            if i + 2 >= b.len() {
                return Err(Error::CallbackInvalid);
            }
            let h = |x: u8| (x as char).to_digit(16).ok_or(Error::CallbackInvalid);
            v.push((h(b[i + 1])? * 16 + h(b[i + 2])?) as u8);
            i += 3;
        } else {
            v.push(if b[i] == b'+' { b' ' } else { b[i] });
            i += 1;
        }
    }
    let s = String::from_utf8(v).map_err(|_| Error::CallbackInvalid)?;
    if s.chars().any(char::is_control) {
        return Err(Error::CallbackInvalid);
    }
    Ok(s)
}
pub fn parameters(s: &str) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for pair in s.split('&') {
        let (k, v) = pair.split_once('=').ok_or(Error::CallbackInvalid)?;
        let (k, v) = (decode(k)?, decode(v)?);
        if out.len() >= 16 || v.len() > 4096 || out.insert(k, v).is_some() {
            return Err(Error::CallbackInvalid);
        }
    }
    Ok(out)
}
pub struct Grant {
    pub code: String,
    pub nonce: String,
    pub verifier: String,
}
impl Drop for Grant {
    fn drop(&mut self) {
        self.code.zeroize();
        self.nonce.zeroize();
        self.verifier.zeroize();
    }
}
pub struct Transaction {
    state: String,
    nonce: String,
    verifier: String,
    expires: i64,
}
impl Drop for Transaction {
    fn drop(&mut self) {
        self.state.zeroize();
        self.nonce.zeroize();
        self.verifier.zeroize();
    }
}
impl Transaction {
    pub fn begin(c: &Config, now: i64) -> Result<(Self, String)> {
        let t = Self {
            state: crypto::b64(&crypto::random(32)?),
            nonce: crypto::b64(&crypto::random(32)?),
            verifier: crypto::b64(&crypto::random(32)?),
            expires: now + c.transaction_seconds,
        };
        let url=format!("{}/login/oauth/authorize?client_id={}&response_type=code&redirect_uri={}&scope={}&state={}&nonce={}&code_challenge={}&code_challenge_method=S256",
            c.issuer,encode(&c.client_id),encode(&c.redirect_uri),encode(&c.scope),t.state,t.nonce,crypto::challenge(&t.verifier));
        Ok((t, url))
    }
    pub fn expired(&self, now: i64) -> bool {
        now >= self.expires
    }
    pub fn complete(&mut self, c: &Config, uri: &str, now: i64) -> Result<Grant> {
        if self.expires == 0 {
            return Err(Error::CallbackInactive);
        }
        if self.expired(now) {
            self.expires = 0;
            return Err(Error::CallbackExpired);
        }
        if uri.len() > 8192 || uri.bytes().any(|x| x <= 32 || matches!(x, b'#' | b'\\')) {
            return Err(Error::CallbackInvalid);
        }
        let (base, query) = uri.split_once('?').ok_or(Error::CallbackInvalid)?;
        if base != c.redirect_uri && base != format!("{}/", c.redirect_uri) {
            return Err(Error::CallbackInvalid);
        }
        let p = parameters(query)?;
        if p.keys().any(|k| {
            ![
                "code",
                "state",
                "iss",
                "session_state",
                "error",
                "error_description",
                "error_uri",
            ]
            .contains(&k.as_str())
        }) {
            return Err(Error::CallbackInvalid);
        }
        let state = p
            .get("state")
            .filter(|s| !s.is_empty())
            .ok_or(Error::CallbackInvalid)?;
        if !crypto::constant_eq(state.as_bytes(), self.state.as_bytes()) {
            return Err(Error::CallbackState);
        }
        if p.get("iss").is_some_and(|iss| iss != &c.issuer) {
            return Err(Error::CallbackInvalid);
        }
        if p.contains_key("error") {
            if p.contains_key("code") {
                return Err(Error::CallbackInvalid);
            }
            self.expires = 0;
            return Err(Error::AuthorizationDenied);
        }
        if p.contains_key("error_description") || p.contains_key("error_uri") {
            return Err(Error::CallbackInvalid);
        }
        let code = p
            .get("code")
            .filter(|s| !s.is_empty())
            .ok_or(Error::CallbackInvalid)?
            .clone();
        self.expires = 0;
        Ok(Grant {
            code,
            nonce: self.nonce.clone(),
            verifier: self.verifier.clone(),
        })
    }
}
pub struct TokenContext<'a> {
    pub now: i64,
    pub nonce: &'a str,
    pub subject: Option<&'a str>,
    pub access: &'a str,
    pub code: &'a str,
}
pub fn validate_jwt(
    token: &str,
    jwks: &Value,
    c: &Config,
    ctx: TokenContext<'_>,
) -> Result<(String, i64)> {
    let validate = || -> Result<(String, i64)> {
        if token.len() > 32768 {
            return Err(Error::InvalidToken);
        }
        let parts: Vec<_> = token.split('.').collect();
        if parts.len() != 3 {
            return Err(Error::InvalidToken);
        }
        let header = strict_json::parse(&crypto::unb64(parts[0])?, 4096)?;
        let claims = strict_json::parse(&crypto::unb64(parts[1])?, 24576)?;
        if !header.is_object() || !claims.is_object() {
            return Err(Error::InvalidToken);
        }
        let alg = text(&header, "alg", 16)?;
        if (alg != "RS256" && alg != "RS512")
            || ["crit", "b64", "jku", "jwk", "x5u"]
                .iter()
                .any(|k| header.get(k).is_some())
            || header.get("typ").is_some_and(|v| v != "JWT")
        {
            return Err(Error::InvalidToken);
        }
        let kid = header.get("kid").and_then(Value::as_str).unwrap_or("");
        if kid.len() > 256 {
            return Err(Error::InvalidToken);
        }
        let keys = jwks["keys"]
            .as_array()
            .filter(|v| v.len() <= 32)
            .ok_or(Error::InvalidToken)?;
        let matches: Vec<_> = keys
            .iter()
            .filter(|k| {
                k["kty"] == "RSA"
                    && (kid.is_empty() || k["kid"] == kid)
                    && k.get("alg").is_none_or(|a| a == &alg)
                    && k.get("use").is_none_or(|u| u == "sig")
                    && k.get("key_ops").is_none_or(|o| {
                        o.as_array()
                            .is_some_and(|a| a.iter().any(|v| v == "verify"))
                    })
            })
            .collect();
        if matches.len() != 1 {
            return Err(Error::InvalidToken);
        }
        let key = matches[0];
        if !crypto::verify_rsa(
            &crypto::unb64(&text(key, "n", 2048)?)?,
            &crypto::unb64(&text(key, "e", 32)?)?,
            format!("{}.{}", parts[0], parts[1]).as_bytes(),
            &crypto::unb64(parts[2])?,
            alg == "RS512",
        ) {
            return Err(Error::InvalidToken);
        }
        if claims["iss"] != c.issuer {
            return Err(Error::InvalidToken);
        }
        let aud = &claims["aud"];
        let matches = aud == &c.client_id
            || aud.as_array().is_some_and(|a| {
                !a.is_empty()
                    && a.len() <= 16
                    && a.iter().all(Value::is_string)
                    && a.iter().any(|x| x == &c.client_id)
                    && (a.len() == 1 || claims.get("azp").is_some())
            });
        if !matches || claims.get("azp").is_some_and(|a| a != &c.client_id) {
            return Err(Error::InvalidToken);
        }
        let date = |k| strict_json::integer(&claims, k, i64::MAX as u64).map(|i| i as i64);
        let (exp, iat) = (date("exp")?, date("iat")?);
        if exp <= ctx.now {
            return Err(Error::TokenExpired);
        }
        if iat > ctx.now + 60
            || iat >= exp
            || (claims.get("nbf").is_some() && date("nbf")? > ctx.now + 60)
        {
            return Err(Error::InvalidToken);
        }
        let subject = text(&claims, "sub", 512)?;
        if ctx.subject.is_some_and(|s| s != subject)
            || (ctx.subject.is_none() && (ctx.nonce.is_empty() || claims.get("nonce").is_none()))
            || claims
                .get("nonce")
                .is_some_and(|n| ctx.nonce.is_empty() || n != ctx.nonce)
        {
            return Err(Error::InvalidToken);
        }
        for (name, input) in [
            ("at_hash", ctx.access),
            ("c_hash", if ctx.subject.is_none() { ctx.code } else { "" }),
        ] {
            if name == "c_hash" && ctx.subject.is_some() {
                continue;
            }
            if let Some(v) = claims.get(name) {
                let d = crypto::digest(input.as_bytes(), alg == "RS512");
                if input.is_empty() || v != &crypto::b64(&d[..d.len() / 2]) {
                    return Err(Error::InvalidToken);
                }
            }
        }
        Ok((subject, exp))
    };
    validate().map_err(|e| {
        if e == Error::TokenExpired {
            e
        } else {
            Error::InvalidToken
        }
    })
}
pub fn normalize_name(s: &str) -> Result<String> {
    let n = s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if s.len() > 512 || !(2..=32).contains(&n.chars().count()) || n.chars().any(char::is_control) {
        return Err(Error::InvalidName);
    }
    Ok(n.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callback_state_replay_expiry_and_ambiguity() {
        let c = Config::default();
        let (mut t, url) = Transaction::begin(&c, 100).unwrap();
        let p = parameters(url.split_once('?').unwrap().1).unwrap();
        let uri = format!("lume://login?code=qa-code&state={}", p["state"]);
        assert!(t.complete(&c, &format!("{uri}&state=x"), 101).is_err());
        assert_eq!(
            t.complete(&c, "lume://login?code=q&state=wrong", 101).err(),
            Some(Error::CallbackState)
        );
        assert!(t.complete(&c, &uri, 101).is_ok());
        assert_eq!(
            t.complete(&c, &uri, 101).err(),
            Some(Error::CallbackInactive)
        );
        let (mut t, _) = Transaction::begin(&c, 100).unwrap();
        assert_eq!(
            t.complete(&c, &uri, 1900).err(),
            Some(Error::CallbackExpired)
        );
        assert!(parameters("a=%00").is_err());
        assert!(parameters("a=%Q0").is_err());
    }
}

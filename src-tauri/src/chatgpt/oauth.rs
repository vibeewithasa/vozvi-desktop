use super::{Failure, RESOURCE, Reply, Result, oauth_failure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use uuid::Uuid;

pub const ISSUER: &str = "https://auth.openai.com";
const CALLBACK: &str = "/auth/callback";
// Browsers send every loopback cookie to this listener, whatever port set it.
const MAX_CALLBACK: usize = 32 * 1024;
const DYNAMIC: &str = "dynamic_agent_client";
const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";

pub struct Attempt {
    pub redirect: String,
    pub verifier: String,
    state: String,
    pub nonce: String,
    address: SocketAddr,
    registration: Option<String>,
}

impl Attempt {
    pub fn new(address: SocketAddr, registration: Option<String>) -> Self {
        let random = || format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        Self {
            redirect: format!("http://{address}{CALLBACK}"),
            address,
            registration,
            verifier: random(),
            state: random(),
            nonce: random(),
        }
    }

    pub fn authorize(&self, host: &str, hint: Option<&str>, consent: bool) -> Url {
        let mut url = Url::parse("https://auth.openai.com/api/accounts/authorize").unwrap();
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(self.verifier.as_bytes()));
        let mut params = url.query_pairs_mut();
        params.extend_pairs([
            ("client_id", self.registration.as_deref().unwrap_or(DYNAMIC)),
            ("ext_agent_host_id", host),
            ("response_type", "code"),
            ("redirect_uri", &self.redirect),
            ("scope", SCOPE),
            ("resource", RESOURCE),
            ("state", &self.state),
            ("nonce", &self.nonce),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
        ]);
        if self.registration.is_none() {
            params.append_pair("agent_name_hint", "Vozvi");
        }
        if let Some(hint) = hint {
            params.append_pair("id_token_hint", hint);
        }
        if consent {
            params.append_pair("prompt", "consent");
        }
        drop(params);
        url
    }

    pub async fn wait(&self, listener: &TcpListener) -> Result<Callback> {
        tokio::time::timeout(Duration::from_secs(180), async {
            loop {
                let (mut socket, _) = listener.accept().await.map_err(|_| Failure("chatgptCallback"))?;
                let callback = tokio::time::timeout(Duration::from_secs(2), async {
                    let request = read_request(&mut socket).await?;
                    let result = self.parse_callback(&request);
                    let response = match &result {
                        Some(Ok(_)) => "200 OK",
                        Some(Err(_)) => "200 OK",
                        None => "400 Bad Request",
                    };
                    let message = match &result {
                        Some(Ok(_)) => "Return to Vozvi to finish connecting. / Vuelve a Vozvi para terminar la conexión.",
                        Some(Err(_)) => "Sign-in stopped. Return to Vozvi. / Se detuvo el inicio de sesión. Vuelve a Vozvi.",
                        None => "Invalid callback. / Solicitud no válida.",
                    };
                    let _ = socket.write_all(format!(
                        "HTTP/1.1 {response}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n{message}",
                        message.len()
                    ).as_bytes()).await;
                    result
                }).await;
                if let Ok(Some(result)) = callback {
                    return result;
                }
            }
        })
        .await
        .map_err(|_| Failure("chatgptLoginTimeout"))?
    }

    fn parse_callback(&self, request: &str) -> Option<Result<Callback>> {
        let mut lines = request.split("\r\n");
        let mut start = lines.next()?.split(' ');
        if start.next()? != "GET" {
            return None;
        }
        let target = start.next()?;
        if !matches!(start.next(), Some("HTTP/1.1" | "HTTP/1.0")) || start.next().is_some() {
            return None;
        }
        let mut hosts = lines
            .take_while(|line| !line.is_empty())
            .filter_map(|line| line.split_once(':'))
            .filter(|(key, _)| key.eq_ignore_ascii_case("Host"));
        if hosts.next()?.1.trim() != self.address.to_string() || hosts.next().is_some() {
            return None;
        }
        let (path, query) = target.split_once('?')?;
        if path != CALLBACK || query.contains('#') {
            return None;
        }
        let mut params = std::collections::HashMap::new();
        for (key, value) in url_pairs(query) {
            if params.insert(key, value).is_some() {
                return None;
            }
        }
        if params.get("state")?.as_str() != self.state {
            return None;
        }
        if let Some(error) = params.get("error") {
            return Some(Err(oauth_failure(error)));
        }
        let code = params
            .get("code")
            .filter(|code| !code.is_empty())?
            .to_string();
        let received = params.get("client_id").map(String::as_str);
        let registration = match (&self.registration, received) {
            (Some(expected), value) if value.is_none_or(|id| id == expected) => expected.clone(),
            (None, Some(id))
                if id != DYNAMIC
                    && !id.is_empty()
                    && id.len() <= 256
                    && id
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte)) =>
            {
                id.to_owned()
            }
            _ => return Some(Err(Failure("chatgptCallback"))),
        };
        Some(Ok(Callback { code, registration }))
    }
}

fn url_pairs(query: &str) -> Vec<(String, String)> {
    let mut url = Url::parse("http://127.0.0.1").unwrap();
    url.set_query(Some(query));
    url.query_pairs().into_owned().collect()
}

async fn read_request(socket: &mut TcpStream) -> Option<String> {
    let mut request = Vec::new();
    let mut buffer = [0; 1024];
    while !request.windows(4).any(|part| part == b"\r\n\r\n") {
        let length = socket.read(&mut buffer).await.ok()?;
        if length == 0 || request.len() + length > MAX_CALLBACK {
            return None;
        }
        request.extend_from_slice(&buffer[..length]);
    }
    String::from_utf8(request).ok()
}

pub struct Callback {
    pub code: String,
    pub registration: String,
}

#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    jwks_uri: Url,
    revocation_endpoint: Url,
}

pub fn official_auth(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some("auth.openai.com")
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
}

pub async fn discover(client: &Client, endpoint: &str, revoke: bool) -> Result<Url> {
    let discovery: Discovery = super::json_response(client.get(endpoint)).await?;
    let url = if revoke {
        discovery.revocation_endpoint
    } else {
        discovery.jwks_uri
    };
    if discovery.issuer != ISSUER || !official_auth(&url) {
        // Only unit tests can point a discovery response at a local fixture.
        #[cfg(test)]
        if discovery.issuer == ISSUER && endpoint.starts_with("http://127.0.0.1:") {
            return Ok(url);
        }
        return Err(Failure("chatgptIdentity"));
    }
    Ok(url)
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Identity {
    pub iss: String,
    pub sub: String,
    pub email: Option<String>,
    #[serde(default)]
    email_verified: bool,
}

#[derive(Deserialize)]
struct Claims {
    #[serde(flatten)]
    identity: Identity,
    nonce: Option<String>,
    aud: serde_json::Value,
    azp: Option<String>,
}

pub async fn verify(
    client: &Client,
    discovery: &str,
    id: &str,
    registration: &str,
    nonce: Option<&str>,
) -> Result<Identity> {
    let url = discover(client, discovery, false).await?;
    let keys = super::json_response(client.get(url)).await?;
    validate(id, &keys, registration, nonce)
}

pub fn validate(
    id: &str,
    keys: &serde_json::Value,
    registration: &str,
    nonce: Option<&str>,
) -> Result<Identity> {
    let invalid = Failure("chatgptIdentity");
    let header = decode_header(id).map_err(|_| invalid)?;
    let kid = header.kid.filter(|id| !id.is_empty()).ok_or(invalid)?;
    if header.alg != Algorithm::RS256 {
        return Err(invalid);
    }
    let mut candidates = keys["keys"]
        .as_array()
        .ok_or(invalid)?
        .iter()
        .filter(|key| key["kid"].as_str() == Some(&kid));
    let key = candidates.next().ok_or(invalid)?;
    if candidates.next().is_some()
        || key["kty"] != "RSA"
        || key.get("alg").is_some_and(|value| value != "RS256")
        || key.get("use").is_some_and(|value| value != "sig")
        || key.get("key_ops").is_some_and(|value| {
            !value
                .as_array()
                .is_some_and(|operations| operations.iter().any(|op| op == "verify"))
        })
    {
        return Err(invalid);
    }
    let rsa = DecodingKey::from_rsa_components(
        key["n"].as_str().ok_or(invalid)?,
        key["e"].as_str().ok_or(invalid)?,
    )
    .map_err(|_| invalid)?;
    let mut validation = Validation::new(Algorithm::RS256);
    // `nbf` tolerates ordinary clock skew between this PC and the issuer. `exp` stays strict.
    validation.leeway = 60;
    validation.reject_tokens_expiring_in_less_than = 60;
    validation.validate_nbf = true;
    validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    validation.set_issuer(&[ISSUER]);
    validation.set_audience(&[registration]);
    let Claims {
        mut identity,
        nonce: actual,
        aud,
        azp,
    } = decode::<Claims>(id, &rsa, &validation)
        .map_err(|_| invalid)?
        .claims;
    if identity.sub.trim().is_empty()
        || nonce.is_some_and(|expected| actual.as_deref() != Some(expected))
        || azp.as_ref().is_some_and(|value| value != registration)
        || (aud.as_array().is_some_and(|values| values.len() > 1) && azp.is_none())
    {
        return Err(invalid);
    }
    if !identity.email_verified {
        identity.email = None;
    }
    Ok(identity)
}

pub async fn exchange(
    client: &Client,
    token: &str,
    callback: &Callback,
    attempt: &Attempt,
) -> Result<Reply> {
    super::json_response(client.post(token).form(&[
        ("grant_type", "authorization_code"),
        ("client_id", &callback.registration),
        ("code", &callback.code),
        ("code_verifier", &attempt.verifier),
        ("redirect_uri", &attempt.redirect),
        ("resource", RESOURCE),
    ]))
    .await
}

pub fn open_browser(url: &str) -> Result<()> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::{HSTRING, PCWSTR, w};
        let url = HSTRING::from(url);
        // Pass the URL as a document argument to Windows' default browser.
        let code = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                &url,
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if code.0 as isize > 32 {
            return Ok(());
        }
    }
    let _ = url;
    Err(Failure("chatgptBrowser"))
}

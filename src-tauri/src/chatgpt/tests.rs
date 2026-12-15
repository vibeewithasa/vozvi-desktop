use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use reqwest::Url;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Mutex as StdMutex;
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;

const CLIENT: &str = "oaiapp_synthetic";
const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";

fn fixture() -> Value {
    // Public fixture generated exclusively for deterministic RS256 tests. Never used at runtime.
    serde_json::from_str(include_str!("synthetic-test-key.json")).unwrap()
}

fn signed(claims: Value) -> String {
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some("vozvi-test-key".into());
    let key = STANDARD.decode(fixture()["key"].as_str().unwrap()).unwrap();
    encode(&header, &claims, &EncodingKey::from_rsa_der(&key)).unwrap()
}

fn claims(client: &str, nonce: &str, subject: &str) -> Value {
    json!({
        "iss": oauth::ISSUER, "aud": client, "exp": now() + 3600, "sub": subject,
        "nonce": nonce, "email": "synthetic@example.test", "email_verified": true,
    })
}

#[test]
fn validates_signature_nonce_issuer_expiry_audience_and_subject() {
    let keys = json!({ "keys": [fixture()["jwk"].clone()] });
    let claims = claims(CLIENT, "nonce", "subject");
    let jwt = signed(claims.clone());
    let identity = oauth::validate(&jwt, &keys, CLIENT, Some("nonce")).unwrap();
    assert_eq!(identity.sub, "subject");
    assert_eq!(identity.email.as_deref(), Some("synthetic@example.test"));
    assert!(matches!(
        oauth::validate(&jwt, &keys, CLIENT, Some("different")),
        Err(Failure("chatgptIdentity"))
    ));
    assert!(matches!(
        oauth::validate(&jwt, &keys, "wrong", Some("nonce")),
        Err(Failure("chatgptIdentity"))
    ));
    for (name, value) in [
        ("iss", json!("https://other.example")),
        ("exp", json!(now() - 1)),
        ("sub", json!("")),
    ] {
        let mut invalid = claims.clone();
        invalid[name] = value;
        assert!(oauth::validate(&signed(invalid), &keys, CLIENT, Some("nonce")).is_err());
    }
    let mut skewed = claims.clone();
    skewed["nbf"] = json!(now() + 30);
    assert!(oauth::validate(&signed(skewed), &keys, CLIENT, Some("nonce")).is_ok());
    let mut future = claims.clone();
    future["nbf"] = json!(now() + 300);
    assert!(oauth::validate(&signed(future), &keys, CLIENT, Some("nonce")).is_err());
    let wrong_signature = format!("{}{}", &jwt[..jwt.rfind('.').unwrap() + 1], "ZmFrZQ");
    assert!(oauth::validate(&wrong_signature, &keys, CLIENT, Some("nonce")).is_err());
    let mut wrong_key = keys.clone();
    wrong_key["keys"][0]["kid"] = json!("different");
    assert!(oauth::validate(&jwt, &wrong_key, CLIENT, Some("nonce")).is_err());
    assert!(!oauth::official_auth(
        &Url::parse("https://auth.openai.com.evil.example/jwks").unwrap()
    ));
    assert!(!oauth::official_auth(
        &Url::parse("https://auth.openai.com:444/jwks").unwrap()
    ));
    assert!(!oauth::official_auth(
        &Url::parse("https://user@auth.openai.com/jwks").unwrap()
    ));
}

struct Mock {
    base: String,
    task: JoinHandle<()>,
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Request {
    method: String,
    path: String,
    bearer: Option<String>,
    body: String,
}

struct Payload {
    status: &'static str,
    kind: &'static str,
    first: String,
    rest: Option<String>,
}

fn reply(status: &'static str, value: Value) -> Payload {
    Payload {
        status,
        kind: "application/json",
        first: value.to_string(),
        rest: None,
    }
}

fn discovery(base: &str) -> Payload {
    reply(
        "200 OK",
        json!({
            "issuer": oauth::ISSUER,
            "jwks_uri": format!("{base}/jwks"),
            "revocation_endpoint": format!("{base}/revoke"),
        }),
    )
}

fn event(value: Value) -> String {
    format!("data: {value}\r\n\r\n")
}

impl Mock {
    async fn listen(handle: impl Fn(Request) -> Payload + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = Arc::new(handle);
        let task = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let handle = handle.clone();
                tokio::spawn(async move {
                    let request = read(&mut stream).await;
                    let payload = handle(request);
                    let length = payload.first.len() + payload.rest.as_ref().map_or(0, String::len);
                    let headers = format!(
                        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.status, payload.kind, length
                    );
                    if stream.write_all(headers.as_bytes()).await.is_err() {
                        return;
                    }
                    if stream.write_all(payload.first.as_bytes()).await.is_err() {
                        return;
                    }
                    if let Some(rest) = payload.rest {
                        tokio::time::sleep(Duration::from_millis(55)).await;
                        let _ = stream.write_all(rest.as_bytes()).await;
                    }
                });
            }
        });
        Self { base, task }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn routes(&self) -> Routes {
        Routes {
            discovery: self.url("/discovery"),
            token: self.url("/token"),
            models: self.url("/models"),
            responses: self.url("/responses"),
        }
    }
}

async fn read(stream: &mut TcpStream) -> Request {
    let mut buffer = Vec::new();
    let mut chunk = [0; 1024];
    let end = loop {
        let length = stream.read(&mut chunk).await.unwrap();
        assert!(length > 0);
        buffer.extend_from_slice(&chunk[..length]);
        if let Some(end) = buffer.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
            break end;
        }
    };
    let headers = String::from_utf8_lossy(&buffer[..end]);
    let mut lines = headers.lines();
    let mut parts = lines.next().unwrap().split_ascii_whitespace();
    let method = parts.next().unwrap().to_owned();
    let path = parts.next().unwrap().to_owned();
    let mut bearer = None;
    let mut length = 0;
    for (name, value) in lines.filter_map(|line| line.split_once(':')) {
        match name.to_ascii_lowercase().as_str() {
            "authorization" => bearer = Some(value.trim().to_owned()),
            "content-length" => length = value.trim().parse::<usize>().unwrap(),
            _ => {}
        }
    }
    let mut body = buffer.split_off(end + 4);
    if body.len() < length {
        let offset = body.len();
        body.resize(length, 0);
        stream.read_exact(&mut body[offset..]).await.unwrap();
    }
    Request {
        method,
        path,
        bearer,
        body: String::from_utf8(body).unwrap(),
    }
}

fn form(body: &str) -> HashMap<String, String> {
    Url::parse(&format!("http://127.0.0.1/?{body}"))
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

fn callback(url: &Url, launched: &mut HashMap<String, String>, fields: &[(&str, &str)]) -> Url {
    *launched = url.query_pairs().into_owned().collect();
    let mut reply = Url::parse(&launched["redirect_uri"]).unwrap();
    reply
        .query_pairs_mut()
        .append_pair("state", &launched["state"])
        .extend_pairs(fields);
    reply
}

fn send_callback(url: Url) {
    tokio::spawn(async move {
        assert!(
            local_provider::client()
                .unwrap()
                .get(url)
                .send()
                .await
                .unwrap()
                .status()
                .is_success()
        );
    });
}

#[tokio::test]
async fn listener_rejects_invalid_callbacks_then_handles_valid_consent_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let attempt = Attempt::new(listener.local_addr().unwrap(), None);
    let mut launched = HashMap::new();
    let good = callback(
        &attempt.authorize("urn:uuid:synthetic", None, false),
        &mut launched,
        &[("error", "access_denied")],
    );
    let client = local_provider::client().unwrap();
    let mut wrong = good.clone();
    wrong
        .query_pairs_mut()
        .clear()
        .append_pair("state", "wrong")
        .append_pair("code", "unused");
    let mut duplicate = good.clone();
    duplicate
        .query_pairs_mut()
        .append_pair("state", &launched["state"]);
    let mut path = good.clone();
    path.set_path("/callback");
    let browser = async {
        for invalid in [wrong, duplicate, path] {
            assert_eq!(
                client.get(invalid).send().await.unwrap().status(),
                StatusCode::BAD_REQUEST
            );
        }
        assert_eq!(
            client
                .get(good.clone())
                .header("Host", "outside.example")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
        assert!(client.get(good).send().await.unwrap().status().is_success());
    };
    let (_, result) = tokio::join!(browser, attempt.wait(&listener));
    assert!(matches!(result, Err(Failure("chatgptConsentDenied"))));
}

#[cfg(windows)]
struct Scratch(PathBuf);

#[cfg(windows)]
impl Scratch {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("vozvi-siwc-test-{}", Uuid::new_v4())))
    }

    fn file(&self) -> PathBuf {
        self.0.join("vault.bin")
    }
}

#[cfg(windows)]
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.file());
        let _ = fs::remove_file(self.file().with_extension("lock"));
        let _ = fs::remove_dir(&self.0);
    }
}

#[cfg(windows)]
#[tokio::test]
async fn registers_retries_expired_code_reuses_host_and_client_cancels_and_preserves_identity() {
    let storage = Scratch::new();
    let file = storage.file();
    let launch = Arc::new(StdMutex::new(HashMap::<String, String>::new()));
    let origin = Arc::new(StdMutex::new(String::new()));
    let log = launch.clone();
    let base = origin.clone();
    let mock = Mock::listen(move |request| {
        assert!(request.bearer.is_none());
        match request.path.as_str() {
            "/discovery" => discovery(&base.lock().unwrap()),
            "/jwks" => reply("200 OK", json!({ "keys": [fixture()["jwk"].clone()] })),
            "/token" => {
                let data = form(&request.body);
                let launched = log.lock().unwrap();
                assert_eq!(request.method, "POST");
                assert_eq!(data["resource"], RESOURCE);
                assert_eq!(data["grant_type"], "authorization_code");
                assert_eq!(data["client_id"], CLIENT);
                assert_eq!(data["redirect_uri"], launched["redirect_uri"]);
                let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(
                    <sha2::Sha256 as sha2::Digest>::digest(data["code_verifier"].as_bytes()),
                );
                assert_eq!(challenge, launched["code_challenge"]);
                assert_eq!(launched["code_challenge_method"], "S256");
                if data["code"] == "expired" {
                    return reply("400 Bad Request", json!({ "error": "invalid_grant" }));
                }
                let sub = if data["code"] == "wrong-account" {
                    "different"
                } else {
                    "subject"
                };
                reply(
                    "200 OK",
                    json!({
                        "access_token": "identity-access", "refresh_token": "identity-refresh",
                        "id_token": signed(claims(CLIENT, &launched["nonce"], sub)),
                        "token_type": "Bearer", "expires_in": 3600, "scope": "openid profile email"
                    }),
                )
            }
            _ => panic!("unexpected synthetic endpoint"),
        }
    })
    .await;
    *origin.lock().unwrap() = mock.base.clone();
    let manager = ChatGpt {
        routes: mock.routes(),
        ..Default::default()
    };

    let expired = manager
        .sign_in(&file, Action::Connect, |url| {
            assert_eq!(
                url.as_str().split('?').next().unwrap(),
                "https://auth.openai.com/api/accounts/authorize"
            );
            let mut launched = launch.lock().unwrap();
            let reply = callback(
                url,
                &mut launched,
                &[("client_id", CLIENT), ("code", "expired")],
            );
            assert_eq!(launched["client_id"], "dynamic_agent_client");
            assert_eq!(launched["agent_name_hint"], "Vozvi");
            assert_eq!(launched["scope"], SCOPES);
            send_callback(reply);
            Ok(())
        })
        .await;
    assert!(matches!(expired, Err(Failure("chatgptExpired"))));
    let original: Store = read_encrypted(&file).unwrap();
    assert!(original.host.starts_with("urn:uuid:"));
    assert_eq!(original.pending.as_deref(), Some(CLIENT));
    assert!(original.accounts.is_empty());

    manager
        .sign_in(&file, Action::Connect, |url| {
            let mut launched = launch.lock().unwrap();
            let reply = callback(url, &mut launched, &[("code", "valid")]);
            assert_eq!(launched["client_id"], CLIENT);
            assert_eq!(launched["ext_agent_host_id"], original.host);
            assert!(!launched.contains_key("agent_name_hint"));
            send_callback(reply);
            Ok(())
        })
        .await
        .unwrap();
    assert!(matches!(manager.bind(), Err(Failure("chatgptPermission"))));

    let mismatch = manager
        .sign_in(&file, Action::EnablePlan, |url| {
            let mut launched = launch.lock().unwrap();
            let reply = callback(url, &mut launched, &[("code", "wrong-account")]);
            assert_eq!(launched["prompt"], "consent");
            assert!(launched.contains_key("id_token_hint"));
            send_callback(reply);
            Ok(())
        })
        .await;
    assert!(matches!(mismatch, Err(Failure("chatgptIdentity"))));
    let connected: Store = read_encrypted(&file).unwrap();
    assert!(connected.pending.is_none());
    assert_eq!(connected.accounts[0].identity.sub, "subject");
    let wire = serde_json::to_string(&manager.action(&file, Action::View).await.unwrap()).unwrap();
    for secret in [
        "identity-access",
        "identity-refresh",
        CLIENT,
        &original.host,
        "subject",
    ] {
        assert!(!wire.contains(secret));
        assert!(!String::from_utf8_lossy(&fs::read(&file).unwrap()).contains(secret));
    }
    assert!(matches!(
        Vault::open(&file),
        Err(Failure("chatgptVaultBusy"))
    ));

    let (started, wait) = oneshot::channel();
    let login = manager.sign_in(&file, Action::Reconnect, |_| {
        started.send(()).unwrap();
        Ok(())
    });
    let cancel = async {
        wait.await.unwrap();
        manager.action(&file, Action::Cancel).await.unwrap();
    };
    let (result, ()) = tokio::join!(login, cancel);
    assert!(matches!(result, Err(Failure("cancelled"))));
    let view = manager.action(&file, Action::View).await.unwrap();
    assert!(!view.signing_in);
    assert_eq!(view.active, connected.active);
    assert!(matches!(manager.bind(), Err(Failure("chatgptPermission"))));
}

#[cfg(windows)]
fn account(access: &str, refresh: &str, model: &str, expired: bool) -> Account {
    Account {
        key: Uuid::new_v4(),
        registration: format!("reg-{access}"),
        identity: serde_json::from_value(claims(CLIENT, "nonce", access)).unwrap(),
        tokens: Some(Tokens {
            access: access.into(),
            refresh: Some(refresh.into()),
            hint: "synthetic-hint".into(),
            scopes: SCOPES.split_ascii_whitespace().map(str::to_owned).collect(),
            expires: if expired { now() - 1 } else { now() + 600 },
            refresh_after: 0,
        }),
        model: Some(model.into()),
        inactive: AccountStatus::Disconnected,
        models: Vec::new(),
        quota_blocked: false,
    }
}

#[cfg(windows)]
#[tokio::test]
async fn rotates_once_under_concurrency_restores_switches_revokes_and_blocks_stale_binding() {
    let storage = Scratch::new();
    let file = storage.file();
    let first = account("access-one", "refresh-one", "one", true);
    let second = account("access-two", "refresh-two", "two", false);
    let (one, two) = (first.key, second.key);
    write_without_backup(
        &file,
        &Store {
            active: Some(one),
            accounts: vec![first, second],
            ..Default::default()
        },
    )
    .unwrap();
    let legacy_backup = crate::local_settings::backup_of(&file);
    std::fs::copy(&file, &legacy_backup).unwrap();
    let base = Arc::new(StdMutex::new(String::new()));
    let origin = base.clone();
    let refreshes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = refreshes.clone();
    let mock = Mock::listen(move |request| match request.path.as_str() {
        "/token" => {
            assert_eq!(request.method, "POST");
            assert_eq!(request.bearer, None);
            let data = form(&request.body);
            assert_eq!(data["grant_type"], "refresh_token");
            assert_eq!(data["refresh_token"], "refresh-one");
            assert_eq!(data["client_id"], "reg-access-one");
            count.fetch_add(1, Ordering::SeqCst);
            reply(
                "200 OK",
                json!({
                    "access_token": "access-rotated", "refresh_token": "refresh-rotated",
                    "token_type": "Bearer", "expires_in": 3600, "scope": SCOPES
                }),
            )
        }
        "/models" => {
            let slug = match request.bearer.as_deref() {
                Some("Bearer access-rotated") => "one",
                Some("Bearer access-two") => "two",
                _ => panic!("unexpected test bearer"),
            };
            reply(
                "200 OK",
                json!({ "models": [
                { "slug": slug, "display_name": "Visible Model", "visibility": "list" },
                { "slug": "autoselect-only", "visibility": "auto" },
                { "slug": "missing-label", "display_name": null, "visibility": "list" }
            ] }),
            )
        }
        "/discovery" => discovery(&origin.lock().unwrap()),
        "/revoke" => {
            let data = form(&request.body);
            assert_eq!(request.bearer, None);
            assert_eq!(data["token"], "refresh-two");
            assert_eq!(data["client_id"], "reg-access-two");
            assert_eq!(data["token_type_hint"], "refresh_token");
            Payload {
                status: "200 OK",
                kind: "text/plain",
                first: String::new(),
                rest: None,
            }
        }
        _ => panic!("unexpected mock request"),
    })
    .await;
    *base.lock().unwrap() = mock.base.clone();
    let manager = Arc::new(ChatGpt {
        routes: mock.routes(),
        ..Default::default()
    });
    let (first, second) = tokio::join!(
        manager.fetch_models(&file, false),
        manager.fetch_models(&file, false)
    );
    first.unwrap();
    second.unwrap();
    assert_eq!(refreshes.load(Ordering::SeqCst), 1);
    assert!(!legacy_backup.exists());
    let stored: Store = read_encrypted(&file).unwrap();
    assert_eq!(
        stored.accounts[0]
            .tokens
            .as_ref()
            .unwrap()
            .refresh
            .as_deref(),
        Some("refresh-rotated")
    );
    assert_eq!(
        stored.accounts[1].tokens.as_ref().unwrap().access,
        "access-two"
    );
    let stale = manager.bind().unwrap();
    let view = manager
        .action(&file, Action::Select { key: two })
        .await
        .unwrap();
    assert_eq!(view.active, Some(two));
    assert_eq!(view.models.len(), 1);
    assert_eq!(view.models[0].slug, "two");
    assert!(matches!(
        manager.complete(&stale, &[], |_| Ok(())).await,
        Err(Failure("cancelled"))
    ));
    assert!(matches!(
        manager
            .action(
                &file,
                Action::SelectModel {
                    model: "one".into()
                }
            )
            .await,
        Err(Failure("chatgptModel"))
    ));
    let signed_out = manager.action(&file, Action::SignOut).await.unwrap();
    assert!(signed_out.notice.is_none());
    assert!(!crate::local_settings::backup_of(&file).exists());
    drop(manager);
    let reopened = Vault::open(&file).unwrap();
    assert_eq!(reopened.store.active, Some(two));
    assert!(reopened.store.accounts[1].tokens.is_none());
    assert!(reopened.store.accounts[0].tokens.is_some());
}

#[tokio::test]
async fn streams_responses_requires_completed_and_reports_errors_without_fallback() {
    let mock = Mock::listen(|request| {
        assert_eq!(request.method, "POST");
        assert_eq!(request.bearer.as_deref(), Some("Bearer synthetic-oauth"));
        if request.path == "/quota" {
            return reply(
                "429 Too Many Requests",
                json!({"error": {"code": "subscription_sharing_usage_limit_exceeded"}}),
            );
        }
        let input: Value = serde_json::from_str(&request.body).unwrap();
        assert_eq!(input["instructions"], "system marker");
        assert_eq!(input["input"][0]["content"], "test question");
        assert_eq!(input["model"], "visible-slug");
        assert_eq!(input["stream"], true);
        assert_eq!(input["store"], false);
        assert!(input.get("messages").is_none());
        assert!(input.get("tools").is_none());
        let first = event(json!({ "type": "response.output_text.delta", "delta": "sí" }));
        let rest = match request.path.as_str() {
            "/complete" => {
                event(json!({"type":"response.completed","response":{"status":"completed"}}))
            }
            "/incomplete" => event(json!({"type":"response.incomplete"})),
            "/failed" => {
                event(json!({"type":"response.failed","response":{"error":{"code":"unexpected"}}}))
            }
            "/error" => {
                event(json!({"type":"error","code":"subscription_sharing_user_not_eligible"}))
            }
            "/done" => "data: [DONE]\r\n\r\n".into(),
            "/cancel" | "/closed" => String::new(),
            _ => panic!("unexpected response fixture"),
        };
        Payload {
            status: "200 OK",
            kind: "text/event-stream",
            first,
            rest: Some(rest),
        }
    })
    .await;
    let client = local_provider::client().unwrap();
    let messages = [
        Message {
            role: "system",
            content: "system marker".into(),
        },
        Message {
            role: "user",
            content: "test question".into(),
        },
    ];
    let start = Instant::now();
    let mut first = None;
    responses::complete(
        &client,
        &mock.url("/complete"),
        "synthetic-oauth",
        "visible-slug",
        &messages,
        &mut Default::default(),
        |delta| {
            assert_eq!(delta, "sí");
            first = Some(start.elapsed());
            Ok(())
        },
    )
    .await
    .unwrap();
    let end = start.elapsed();
    println!(
        "Responses mock first token {} ms, completion {} ms",
        first.unwrap().as_millis(),
        end.as_millis()
    );
    assert!(end.saturating_sub(first.unwrap()) >= Duration::from_millis(35));
    for (path, expected) in [
        ("/incomplete", "incomplete"),
        ("/failed", "chatgptService"),
        ("/error", "chatgptNotEligible"),
        ("/done", "chatgptInterrupted"),
        ("/closed", "chatgptInterrupted"),
        ("/quota", "quota"),
    ] {
        assert_eq!(
            responses::complete(
                &client,
                &mock.url(path),
                "synthetic-oauth",
                "visible-slug",
                &messages,
                &mut Default::default(),
                |_| Ok(())
            )
            .await,
            Err(Failure(expected))
        );
    }
    assert_eq!(
        responses::complete(
            &client,
            &mock.url("/cancel"),
            "synthetic-oauth",
            "visible-slug",
            &messages,
            &mut Default::default(),
            |_| Err(Failure("cancelled"))
        )
        .await,
        Err(Failure("cancelled"))
    );
}

#[test]
fn production_routes_are_fixed_and_storage_migrates_to_api() {
    let routes = Routes::default();
    assert_eq!(
        routes.token,
        "https://auth.openai.com/api/accounts/oauth/token"
    );
    assert_eq!(routes.models, "https://api.openai.com/v1/models");
    assert_eq!(routes.responses, "https://api.openai.com/v1/responses");
    assert_eq!(
        routes.discovery,
        "https://auth.openai.com/.well-known/openid-configuration"
    );
    let old: crate::local_settings::Settings = serde_json::from_value(json!({
        "endpoint": "http://127.0.0.1:8099/compatible", "model": "existing-model",
    }))
    .unwrap();
    assert_eq!(old.provider, crate::local_settings::Provider::Api);
    assert_eq!(old.model, "existing-model");
}

fn stream(events: &[Value]) -> String {
    events
        .iter()
        .map(|value| {
            let name = value["type"].as_str().unwrap();
            format!("event: {name}\ndata: {value}\n\n")
        })
        .collect()
}

fn completed() -> Value {
    json!({"type":"response.completed","response":{"status":"completed"}})
}

#[tokio::test]
async fn diagnoses_each_failed_inference_without_leaking_account_data() {
    let mock = Mock::listen(|request| {
        let ok = |kind, first| Payload {
            status: "200 OK",
            kind,
            first,
            rest: None,
        };
        let delta = json!({"type":"response.output_text.delta","delta":"text"});
        match request.path.as_str() {
            "/rejected" => reply(
                "400 Bad Request",
                json!({"error": {
                    "code": "subscription_sharing_unsupported_capability",
                    "type": "invalid_request_error",
                    "param": "instructions",
                    "message": format!("Not for person@example.test {}", "k".repeat(60)),
                }}),
            ),
            "/admission" => reply("403 Forbidden", json!({"detail": "Region not permitted"})),
            "/json" => reply("200 OK", json!({"detail": "No stream"})),
            "/odd-type" => ok("application/octet-stream", stream(&[delta, completed()])),
            "/silent" => ok("text/event-stream", stream(&[completed()])),
            "/garbage" => ok("text/event-stream", "data: not-json\n\n".into()),
            "/huge" => ok(
                "text/event-stream",
                format!("data: {}\n\n", "x".repeat(300_000)),
            ),
            "/cut" => ok("text/event-stream", stream(&[delta])),
            "/reason" => ok(
                "text/event-stream",
                stream(&[json!({"type":"response.incomplete","response":{
                    "incomplete_details":{"reason":"max_output_tokens"}}})]),
            ),
            _ => panic!("unexpected response fixture"),
        }
    })
    .await;
    let client = local_provider::client().unwrap();
    let messages = [Message {
        role: "user",
        content: "PRIVATE_QUESTION".into(),
    }];
    for (path, error, outcome) in [
        ("/rejected", Some("chatgptCapability"), "http"),
        ("/admission", Some("chatgptRestricted"), "http"),
        ("/json", Some("response"), "jsonBody"),
        ("/odd-type", None, "completed"),
        ("/silent", Some("chatgptEmpty"), "noText"),
        ("/garbage", Some("response"), "invalidJson"),
        ("/huge", Some("response"), "frameTooLarge"),
        ("/cut", Some("chatgptInterrupted"), "streamEnded"),
        ("/reason", Some("incomplete"), "incomplete"),
    ] {
        let mut diagnostic = Diagnostic::default();
        let result = responses::complete(
            &client,
            &mock.url(path),
            "synthetic-oauth",
            "visible-slug",
            &messages,
            &mut diagnostic,
            |_| Ok(()),
        )
        .await;
        assert_eq!(result.err(), error.map(Failure), "{path}");
        assert_eq!(diagnostic.outcome, outcome, "{path}");
        assert!(diagnostic.status.is_some(), "{path}");
        let wire = serde_json::to_string(&diagnostic).unwrap();
        for secret in [
            "synthetic-oauth",
            "PRIVATE_QUESTION",
            "person@",
            "kkkkkkkk",
            "Not for",
            "Region not permitted",
            "No stream",
        ] {
            assert!(!wire.contains(secret), "{path} {secret}");
        }
        match path {
            "/rejected" => assert_eq!(diagnostic.param.as_deref(), Some("instructions")),
            "/admission" => assert_eq!(diagnostic.shape, Some("detail")),
            "/reason" => assert_eq!(diagnostic.code.as_deref(), Some("max_output_tokens")),
            _ => {}
        }
    }
}

#[cfg(windows)]
#[tokio::test]
async fn connection_check_sends_only_the_documented_minimal_body() {
    let storage = Scratch::new();
    let file = storage.file();
    let only = account("access-one", "refresh-one", "visible-slug", false);
    write_without_backup(
        &file,
        &Store {
            active: Some(only.key),
            accounts: vec![only],
            ..Default::default()
        },
    )
    .unwrap();
    let mock = Mock::listen(|request| {
        if request.path == "/models" {
            return reply(
                "200 OK",
                json!({"models": [
                    {"slug": "visible-slug", "display_name": "Visible Model", "visibility": "list"}
                ]}),
            );
        }
        assert_eq!(request.path, "/responses");
        assert_eq!(request.bearer.as_deref(), Some("Bearer access-one"));
        assert_eq!(
            serde_json::from_str::<Value>(&request.body).unwrap(),
            json!({
                "model": "visible-slug",
                "input": [{"role": "user", "content": "Say exactly: Hello, world!"}],
                "store": false,
                "stream": true,
            })
        );
        Payload {
            status: "200 OK",
            kind: "text/event-stream",
            first: stream(&[
                json!({"type":"response.created"}),
                json!({"type":"response.reasoning_summary_text.delta","delta":"REASONING"}),
                json!({"type":"response.output_text.delta","delta":"Hello, world!"}),
                json!({"type":"response.output_text.done","text":"Hello, world!"}),
                completed(),
            ]),
            rest: None,
        }
    })
    .await;
    let manager = Arc::new(ChatGpt {
        routes: mock.routes(),
        ..Default::default()
    });
    manager.fetch_models(&file, false).await.unwrap();
    let view = manager.check(&file).await.unwrap();
    assert_eq!(view.check_reply.as_deref(), Some("Hello, world!"));
    let diagnostic = view.diagnostic.unwrap();
    assert_eq!(diagnostic.outcome, "completed");
    assert_eq!(diagnostic.text_deltas, 1);
    assert_eq!(diagnostic.model.as_deref(), Some("visible-slug"));
    assert_eq!(diagnostic.events.len(), 5);
}

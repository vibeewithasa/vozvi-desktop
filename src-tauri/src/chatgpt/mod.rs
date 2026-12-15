//! Native Sign in with ChatGPT. Nothing in the credential vault is serialized to IPC.
mod oauth;
mod responses;

use crate::local_provider;
use crate::local_settings::{discard_backup, read_encrypted, write_without_backup};
use crate::prompt_builder::Message;
use oauth::{Attempt, Identity};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::TcpListener;
use tokio::sync::{Mutex, oneshot};
use uuid::Uuid;

const RESOURCE: &str = "https://api.openai.com/v1";
const USAGE: &str = "https://chatgpt.com/settings/usage";
const MAX_DOCUMENT: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure(pub &'static str);

const CHECK_PROMPT: &str = "Say exactly: Hello, world!";

type Result<T> = std::result::Result<T, Failure>;

struct Routes {
    discovery: String,
    token: String,
    models: String,
    responses: String,
}

impl Default for Routes {
    fn default() -> Self {
        Self {
            discovery: "https://auth.openai.com/.well-known/openid-configuration".into(),
            token: "https://auth.openai.com/api/accounts/oauth/token".into(),
            models: format!("{RESOURCE}/models"),
            responses: format!("{RESOURCE}/responses"),
        }
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct Store {
    host: String,
    welcomed: bool,
    pending: Option<String>,
    active: Option<Uuid>,
    accounts: Vec<Account>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Account {
    key: Uuid,
    registration: String,
    identity: Identity,
    tokens: Option<Tokens>,
    model: Option<String>,
    inactive: AccountStatus,
    #[serde(skip)]
    models: Vec<Model>,
    #[serde(default)]
    quota_blocked: bool,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum AccountStatus {
    Disconnected,
    IdentityOnly,
    Authorized,
    NotEligible,
    Expired,
    Revoked,
}

#[derive(Clone, Deserialize, Serialize)]
struct Tokens {
    access: String,
    refresh: Option<String>,
    hint: String,
    scopes: Vec<String>,
    expires: u64,
    refresh_after: u64,
}

#[derive(Deserialize)]
struct Reply {
    access_token: String,
    refresh_token: Option<String>,
    id_token: Option<String>,
    token_type: String,
    expires_in: u64,
    scope: Option<String>,
    earliest_refresh_at: Option<Value>,
}

impl Reply {
    fn into_tokens(self, hint: String, previous: Option<&Tokens>) -> Result<Tokens> {
        let invalid = Failure("chatgptIdentity");
        if !self.token_type.eq_ignore_ascii_case("bearer")
            || self.access_token.is_empty()
            || self.expires_in == 0
            || (previous.is_some() && self.refresh_token.as_ref().is_none_or(String::is_empty))
        {
            return Err(invalid);
        }
        let scopes = self
            .scope
            .map(|scope| {
                scope
                    .split_ascii_whitespace()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .or_else(|| previous.map(|tokens| tokens.scopes.clone()))
            .unwrap_or_default();
        let tokens = Tokens {
            access: self.access_token,
            refresh: self.refresh_token.filter(|token| !token.is_empty()),
            hint,
            scopes,
            expires: now().saturating_add(self.expires_in),
            refresh_after: self
                .earliest_refresh_at
                .and_then(|value| value.as_u64())
                .unwrap_or(0),
        };
        if tokens.allows_plan() && tokens.refresh.is_none() {
            return Err(invalid);
        }
        Ok(tokens)
    }
}

impl Tokens {
    fn allows_plan(&self) -> bool {
        ["chatgpt.tokens.use.direct", "resource.invoke"]
            .iter()
            .all(|scope| self.scopes.iter().any(|value| value == scope))
    }
}

impl Account {
    fn status(&self) -> AccountStatus {
        match &self.tokens {
            None => self.inactive,
            Some(_) if self.inactive == AccountStatus::NotEligible => self.inactive,
            Some(tokens) if tokens.expires <= now() && tokens.refresh.is_none() => {
                AccountStatus::Expired
            }
            Some(tokens) if tokens.allows_plan() => AccountStatus::Authorized,
            Some(_) => AccountStatus::IdentityOnly,
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Model {
    slug: String,
    display_name: String,
}

#[derive(Deserialize)]
struct Listing {
    slug: Option<String>,
    display_name: Option<String>,
    visibility: Option<String>,
}

#[derive(Deserialize)]
struct Catalog {
    models: Vec<Listing>,
}

impl Catalog {
    fn selectable(self) -> Vec<Model> {
        let mut seen = std::collections::HashSet::new();
        self.models
            .into_iter()
            .filter_map(|listing| {
                let (slug, display_name) = (listing.slug?, listing.display_name?);
                (listing.visibility.as_deref() == Some("list")
                    && !slug.trim().is_empty()
                    && !display_name.trim().is_empty()
                    && seen.insert(slug.clone()))
                .then_some(Model { slug, display_name })
            })
            .collect()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AccountView {
    key: Uuid,
    email: Option<String>,
    status: AccountStatus,
}

/// In-memory troubleshooting metadata. Provider error messages and free-form details are discarded.
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Diagnostic {
    /// Where the request stopped; `completed` on success.
    outcome: &'static str,
    status: Option<u16>,
    request_id: Option<String>,
    model: Option<String>,
    content_type: Option<String>,
    shape: Option<&'static str>,
    code: Option<String>,
    kind: Option<String>,
    param: Option<String>,
    events: Vec<String>,
    text_deltas: usize,
    duration_ms: u64,
}

impl Diagnostic {
    fn saw(&mut self, event: &str) {
        let name = safe(event).unwrap_or_else(|| "untyped".into());
        if self.events.len() < 32 && !self.events.contains(&name) {
            self.events.push(name);
        }
    }

    /// Reads an error from `{"error": ...}`, `{"detail": ...}` or a flat error event.
    fn describe(&mut self, value: &Value) {
        let error = value.get("error").unwrap_or(value);
        self.code = error_code(value).and_then(safe);
        self.kind = error["type"].as_str().and_then(safe);
        self.param = error["param"].as_str().and_then(safe);
    }
}

fn safe(text: &str) -> Option<String> {
    (!text.is_empty()
        && text.len() <= 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-[]".contains(&byte)))
    .then(|| text.to_owned())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    accounts: Vec<AccountView>,
    active: Option<Uuid>,
    pending_registration: bool,
    signing_in: bool,
    models: Vec<Model>,
    model: Option<String>,
    notice: Option<&'static str>,
    welcome: bool,
    quota_blocked: bool,
    diagnostic: Option<Diagnostic>,
    /// Reply to the user-initiated connection check, whose prompt is fixed and synthetic.
    check_reply: Option<String>,
}

struct Vault {
    store: Store,
    file: PathBuf,
    _lock: File,
    dirty: bool,
    notice: Option<&'static str>,
    diagnostic: Option<Diagnostic>,
    epoch: u64,
    login: Option<oneshot::Sender<()>>,
}

impl Vault {
    fn open(file: &Path) -> Result<Self> {
        fs::create_dir_all(file.parent().ok_or(Failure("settings"))?)
            .map_err(|_| Failure("settings"))?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(file.with_extension("lock"))
            .map_err(|_| Failure("settings"))?;
        lock.try_lock().map_err(|_| Failure("chatgptVaultBusy"))?;
        let store = read_encrypted(file).map_err(Failure)?;
        if file.try_exists().map_err(|_| Failure("settings"))? {
            discard_backup(file).map_err(|_| Failure("settings"))?;
        }
        Ok(Self {
            store,
            file: file.into(),
            _lock: lock,
            dirty: false,
            notice: None,
            diagnostic: None,
            epoch: 0,
            login: None,
        })
    }

    fn update(&mut self, change: impl FnOnce(&mut Store)) -> Result<()> {
        self.flush()?;
        let mut store = self.store.clone();
        change(&mut store);
        write_without_backup(&self.file, &store).map_err(Failure)?;
        self.store = store;
        Ok(())
    }

    // A server rotation cannot be rolled back. Keep its replacement in RAM even if the local write
    // fails, and require a successful write before another request uses it.
    fn flush(&mut self) -> Result<()> {
        if self.dirty {
            write_without_backup(&self.file, &self.store).map_err(Failure)?;
            self.dirty = false;
        }
        Ok(())
    }

    fn active(&self) -> Result<&Account> {
        self.store
            .accounts
            .iter()
            .find(|account| Some(account.key) == self.store.active)
            .ok_or(Failure("chatgptDisconnected"))
    }

    fn view(&self) -> View {
        let active = self.active().ok();
        View {
            active: self.store.active,
            pending_registration: self.store.pending.is_some(),
            signing_in: self.login.is_some(),
            accounts: self
                .store
                .accounts
                .iter()
                .map(|account| AccountView {
                    key: account.key,
                    email: account.identity.email.clone(),
                    status: account.status(),
                })
                .collect(),
            models: active
                .map(|account| account.models.clone())
                .unwrap_or_default(),
            model: active.and_then(|account| account.model.clone()),
            notice: self.notice,
            welcome: !self.store.welcomed,
            quota_blocked: active.is_some_and(|account| account.quota_blocked),
            diagnostic: self.diagnostic.clone(),
            check_reply: None,
        }
    }

    fn index(&self, key: Uuid) -> Result<usize> {
        self.store
            .accounts
            .iter()
            .position(|account| account.key == key)
            .ok_or(Failure("chatgptDisconnected"))
    }
}

#[derive(Clone)]
pub struct Binding {
    key: Uuid,
    model: String,
    epoch: u64,
}

impl Binding {
    pub fn model(&self) -> &str {
        &self.model
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", tag = "action")]
pub enum Action {
    View,
    Connect,
    Reconnect,
    EnablePlan,
    Cancel,
    Select { key: Uuid },
    SelectModel { model: String },
    RefreshModels,
    SignOut,
    ManageUsage,
    AcknowledgePlan,
    DiscardPending,
}

#[derive(Default)]
pub struct ChatGpt {
    state: Mutex<Option<Vault>>,
    routes: Routes,
    editing: AtomicBool,
}

pub struct Edit<'a>(&'a AtomicBool);

impl Drop for Edit<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl ChatGpt {
    pub fn edit(&self) -> Result<Edit<'_>> {
        self.editing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Edit(&self.editing))
            .map_err(|_| Failure("chatgptBusy"))
    }

    pub fn editing(&self) -> bool {
        self.editing.load(Ordering::Acquire)
    }

    fn open<'a>(state: &'a mut Option<Vault>, file: &Path) -> Result<&'a mut Vault> {
        if state.is_none() {
            *state = Some(Vault::open(file)?);
        }
        Ok(state.as_mut().unwrap())
    }

    pub fn bind(&self) -> Result<Binding> {
        if self.editing() {
            return Err(Failure("chatgptBusy"));
        }
        let state = self.state.try_lock().map_err(|_| Failure("chatgptBusy"))?;
        let vault = state.as_ref().ok_or(Failure("chatgptDisconnected"))?;
        let account = vault.active()?;
        require_plan(account)?;
        if account.quota_blocked {
            return Err(Failure("quota"));
        }
        let model = account
            .model
            .as_ref()
            .filter(|model| account.models.iter().any(|item| &item.slug == *model))
            .ok_or(Failure("chatgptModel"))?;
        Ok(Binding {
            key: account.key,
            model: model.clone(),
            epoch: vault.epoch,
        })
    }

    pub async fn action(&self, file: &Path, action: Action) -> Result<View> {
        match action {
            Action::Connect | Action::Reconnect | Action::EnablePlan => {
                self.sign_in(file, action, |url| oauth::open_browser(url.as_str()))
                    .await?;
            }
            Action::ManageUsage => oauth::open_browser(USAGE)?,
            Action::View => (),
            Action::AcknowledgePlan => {
                let mut state = self.state.lock().await;
                let vault = Self::open(&mut state, file)?;
                require_plan(vault.active()?)?;
                vault.update(|store| store.welcomed = true)?;
            }
            Action::DiscardPending => {
                let mut state = self.state.lock().await;
                let vault = Self::open(&mut state, file)?;
                vault.update(|store| store.pending = None)?;
                vault.notice = None;
            }
            Action::Cancel => {
                if let Some(vault) = self.state.lock().await.as_mut()
                    && let Some(cancel) = vault.login.take()
                {
                    let _ = cancel.send(());
                }
            }
            Action::RefreshModels => {
                self.fetch_models(file, true).await?;
            }
            Action::SignOut => self.sign_out(file).await?,
            Action::Select { key } => {
                let mut state = self.state.lock().await;
                let vault = Self::open(&mut state, file)?;
                let index = vault.index(key)?;
                vault.update(|store| {
                    store.active = Some(key);
                    store.accounts[index].models.clear();
                })?;
                vault.epoch += 1;
                vault.notice = None;
                vault.diagnostic = None;
                drop(state);
                // On a switch the model list must come from the newly active account.
                self.load_catalog_for_authorized(file).await;
            }
            Action::SelectModel { model } => {
                let mut state = self.state.lock().await;
                let vault = Self::open(&mut state, file)?;
                let active = vault.active()?;
                require_plan(active)?;
                if !active.models.iter().any(|item| item.slug == model) {
                    return Err(Failure("chatgptModel"));
                }
                let index = vault.index(active.key)?;
                vault.update(|store| store.accounts[index].model = Some(model))?;
                vault.epoch += 1;
                vault.notice = None;
            }
        }
        let mut state = self.state.lock().await;
        Ok(Self::open(&mut state, file)?.view())
    }

    async fn load_catalog_for_authorized(&self, file: &Path) {
        let authorized = self
            .state
            .lock()
            .await
            .as_ref()
            .and_then(|vault| vault.active().ok())
            .is_some_and(|account| account.status() == AccountStatus::Authorized);
        if authorized
            && let Err(failure) = self.fetch_models(file, false).await
            && let Some(vault) = self.state.lock().await.as_mut()
        {
            vault.notice = Some(failure.0);
        }
    }

    async fn sign_in(
        &self,
        file: &Path,
        action: Action,
        launch: impl FnOnce(&reqwest::Url) -> Result<()>,
    ) -> Result<()> {
        let client = account_client()?;
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| Failure("chatgptCallback"))?;
        let address = listener
            .local_addr()
            .map_err(|_| Failure("chatgptCallback"))?;
        let (attempt, url, mut cancel, expected) = {
            let mut state = self.state.lock().await;
            let vault = Self::open(&mut state, file)?;
            vault.notice = None;
            vault.diagnostic = None;
            if vault.store.host.is_empty() {
                vault.update(|store| store.host = format!("urn:uuid:{}", Uuid::new_v4()))?;
            }
            let returning = !matches!(action, Action::Connect);
            let active = if returning {
                Some(vault.active()?)
            } else {
                None
            };
            let registration = active
                .map(|account| account.registration.clone())
                .or_else(|| vault.store.pending.clone());
            let expected = active.map(|account| (account.key, account.identity.clone()));
            let hint = active
                .and_then(|account| account.tokens.as_ref())
                .map(|tokens| tokens.hint.as_str());
            let attempt = Attempt::new(address, registration);
            let url = attempt.authorize(
                &vault.store.host,
                hint,
                matches!(action, Action::EnablePlan),
            );
            let (sender, cancel) = oneshot::channel();
            vault.login = Some(sender);
            (attempt, url, cancel, expected)
        };
        let result = async {
            launch(&url)?;
            let callback = tokio::select! {
                biased;
                _ = &mut cancel => return Err(Failure("cancelled")),
                value = attempt.wait(&listener) => value?,
            };
            drop(listener);
            // Keep the issued ID even if code exchange fails. The next attempt can reauthorize it.
            if expected.is_none() {
                let mut state = self.state.lock().await;
                let vault = Self::open(&mut state, file)?;
                if vault.store.accounts.iter().any(|account| account.registration == callback.registration) {
                    return Err(Failure("chatgptIdentity"));
                }
                if vault.store.pending.as_ref() != Some(&callback.registration) {
                    vault.update(|store| store.pending = Some(callback.registration.clone()))?;
                }
            }
            let (tokens, identity) = tokio::select! {
                biased;
                _ = &mut cancel => return Err(Failure("cancelled")),
                value = async {
                    let reply = oauth::exchange(&client, &self.routes.token, &callback, &attempt).await?;
                    let hint = reply.id_token.clone().ok_or(Failure("chatgptIdentity"))?;
                    let identity = oauth::verify(&client, &self.routes.discovery, &hint,
                        &callback.registration, Some(&attempt.nonce)).await?;
                    Ok((reply.into_tokens(hint, None)?, identity))
                } => value?,
            };
            if expected.as_ref().is_some_and(|(_, previous)|
                previous.iss != identity.iss || previous.sub != identity.sub)
            {
                return Err(Failure("chatgptIdentity"));
            }
            let mut state = self.state.lock().await;
            let vault = Self::open(&mut state, file)?;
            if vault.login.is_none() {
                return Err(Failure("cancelled"));
            }
            let account = expected.as_ref().and_then(|(key, _)| vault.index(*key).ok());
            let key = expected.map(|(key, _)| key).unwrap_or_else(Uuid::new_v4);
            vault.update(|store| {
                if let Some(index) = account {
                    let entry = &mut store.accounts[index];
                    entry.identity = identity;
                    entry.tokens = Some(tokens);
                    entry.inactive = AccountStatus::Disconnected;
                    entry.models.clear();
                    entry.quota_blocked = false;
                } else {
                    store.accounts.push(Account {
                        key, registration: callback.registration, identity, tokens: Some(tokens),
                        model: None, inactive: AccountStatus::Disconnected, models: Vec::new(), quota_blocked: false,
                    });
                    store.pending = None;
                }
                store.active = Some(key);
            })?;
            vault.epoch += 1;
            Ok(())
        }.await;
        if let Some(vault) = self.state.lock().await.as_mut() {
            vault.login = None;
        }
        result?;
        self.load_catalog_for_authorized(file).await;
        Ok(())
    }

    async fn fetch_models(&self, file: &Path, resume: bool) -> Result<()> {
        let mut state = self.state.lock().await;
        let vault = Self::open(&mut state, file)?;
        let index = vault.index(vault.active()?.key)?;
        let client = account_client()?;
        let access = self.access(vault, index, &client).await?;
        vault.diagnostic = None;
        let mut diagnostic = Diagnostic {
            outcome: "models",
            ..Default::default()
        };
        let catalog: Catalog = match json_response_with(
            client.get(&self.routes.models).bearer_auth(access),
            &mut diagnostic,
        )
        .await
        {
            Ok(catalog) => catalog,
            Err(error) => {
                vault.diagnostic = diagnostic.status.map(|_| diagnostic);
                invalidate(vault, index, error)?;
                vault.notice = Some(error.0);
                return Err(error);
            }
        };
        vault.notice = None;
        let account = &mut vault.store.accounts[index];
        account.models = catalog.selectable();
        if resume && account.quota_blocked {
            account.quota_blocked = false;
            vault.dirty = true;
            vault.flush()?;
        }
        Ok(())
    }

    async fn access(&self, vault: &mut Vault, index: usize, client: &Client) -> Result<String> {
        vault.flush()?;
        let account = &vault.store.accounts[index];
        require_plan(account)?;
        let tokens = account
            .tokens
            .as_ref()
            .ok_or(Failure("chatgptDisconnected"))?;
        let current = now();
        if tokens.expires > current
            && (tokens.expires > current.saturating_add(60) || tokens.refresh_after > current)
        {
            return Ok(tokens.access.clone());
        }
        let refresh = tokens.refresh.as_ref().ok_or(Failure("chatgptExpired"))?;
        let registration = &account.registration;
        let reply: Reply = match json_response(client.post(&self.routes.token).form(&[
            ("grant_type", "refresh_token"),
            ("client_id", registration),
            ("refresh_token", refresh),
            ("resource", RESOURCE),
        ]))
        .await
        {
            Ok(reply) => reply,
            Err(error) => {
                invalidate(vault, index, error)?;
                return Err(error);
            }
        };
        let hint = if let Some(id) = &reply.id_token {
            match oauth::verify(client, &self.routes.discovery, id, registration, None).await {
                Ok(identity)
                    if identity.iss == account.identity.iss
                        && identity.sub == account.identity.sub =>
                {
                    id.clone()
                }
                Err(Failure("network" | "timeout" | "chatgptUnavailable")) => tokens.hint.clone(),
                _ => {
                    invalidate(vault, index, Failure("chatgptRevoked"))?;
                    return Err(Failure("chatgptIdentity"));
                }
            }
        } else {
            tokens.hint.clone()
        };
        let next = match reply.into_tokens(hint, Some(tokens)) {
            Ok(next) => next,
            Err(error) => {
                invalidate(vault, index, Failure("chatgptRevoked"))?;
                return Err(error);
            }
        };
        vault.store.accounts[index].tokens = Some(next);
        vault.dirty = true;
        vault.flush()?;
        require_plan(&vault.store.accounts[index])?;
        Ok(vault.store.accounts[index]
            .tokens
            .as_ref()
            .unwrap()
            .access
            .clone())
    }

    async fn sign_out(&self, file: &Path) -> Result<()> {
        let (refresh, registration, client, local_storage) = {
            let mut state = self.state.lock().await;
            let vault = Self::open(&mut state, file)?;
            let index = vault.index(vault.active()?.key)?;
            let account = &mut vault.store.accounts[index];
            let refresh = account.tokens.take().and_then(|tokens| tokens.refresh);
            account.models.clear();
            account.quota_blocked = false;
            account.inactive = AccountStatus::Disconnected;
            let registration = account.registration.clone();
            vault.notice = None;
            vault.diagnostic = None;
            vault.epoch += 1;
            vault.dirty = true;
            (refresh, registration, account_client(), vault.flush())
        };
        let mut confirmed = true;
        if let Some(refresh) = refresh {
            confirmed = false;
            if let Ok(client) = client {
                // One retry for transient network and service failures. Local credentials are
                // already cleared, regardless of the revocation outcome.
                for _ in 0..2 {
                    let result = async {
                        let url = oauth::discover(&client, &self.routes.discovery, true).await?;
                        let response = client
                            .post(url)
                            .form(&[
                                ("token", refresh.as_str()),
                                ("token_type_hint", "refresh_token"),
                                ("client_id", &registration),
                            ])
                            .send()
                            .await
                            .map_err(network_failure)?;
                        let mut response = checked(response).await?;
                        if response.status() != StatusCode::OK
                            || !body(&mut response).await?.is_empty()
                        {
                            return Err(Failure("chatgptService"));
                        }
                        Ok(())
                    }
                    .await;
                    match result {
                        Ok(()) => {
                            confirmed = true;
                            break;
                        }
                        Err(Failure("network" | "timeout" | "chatgptUnavailable")) => continue,
                        Err(_) => break,
                    }
                }
            }
        }
        if let Some(vault) = self.state.lock().await.as_mut() {
            if !confirmed {
                vault.notice = Some("chatgptRevocationUnconfirmed");
            }
            if local_storage.is_err() && vault.flush().is_err() {
                return Err(Failure(if confirmed {
                    "chatgptSignOutStorage"
                } else {
                    "chatgptSignOutUnconfirmed"
                }));
            }
        }
        Ok(())
    }

    /// One request with the documented minimal body: no instructions, context or history. It spends
    /// plan usage, so only an explicit user action calls it. The outcome is reported in the view.
    pub async fn check(self: &Arc<Self>, file: &Path) -> Result<View> {
        Self::open(&mut *self.state.lock().await, file)?;
        let binding = self.bind()?;
        let messages = [Message {
            role: "user",
            content: CHECK_PROMPT.into(),
        }];
        let mut reply = String::new();
        let result = self
            .complete(&binding, &messages, |delta| {
                if reply.len() < 80 {
                    reply.push_str(delta);
                }
                Ok(())
            })
            .await;
        let mut state = self.state.lock().await;
        let mut view = Self::open(&mut state, file)?.view();
        view.check_reply = result.is_ok().then(|| reply.chars().take(80).collect());
        Ok(view)
    }

    pub async fn complete(
        self: &Arc<Self>,
        binding: &Binding,
        messages: &[Message],
        receive: impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        let client = local_provider::client().map_err(Failure)?;
        let manager = self.clone();
        let bound = binding.clone();
        let refresh_client = account_client()?;
        // Dropping a generation cancels its inference but never an in-progress token rotation.
        let access = tauri::async_runtime::spawn(async move {
            let mut state = manager.state.lock().await;
            let vault = state.as_mut().ok_or(Failure("chatgptDisconnected"))?;
            if manager.editing()
                || vault.store.active != Some(bound.key)
                || vault.epoch != bound.epoch
            {
                return Err(Failure("cancelled"));
            }
            let index = vault.index(bound.key)?;
            if vault.store.accounts[index].quota_blocked {
                return Err(Failure("quota"));
            }
            manager.access(vault, index, &refresh_client).await
        })
        .await
        .map_err(|_| Failure("cancelled"))?;
        let mut diagnostic = Diagnostic {
            model: Some(binding.model.clone()),
            ..Default::default()
        };
        let access = match access {
            Ok(access) => access,
            Err(error) => {
                if let Some(vault) = self.state.lock().await.as_mut() {
                    diagnostic.outcome = "beforeRequest";
                    diagnostic.code = Some(error.0.into());
                    vault.diagnostic = Some(diagnostic);
                }
                return Err(error);
            }
        };
        let started = Instant::now();
        let result = responses::complete(
            &client,
            &self.routes.responses,
            &access,
            &binding.model,
            messages,
            &mut diagnostic,
            receive,
        )
        .await;
        diagnostic.duration_ms = started.elapsed().as_millis() as u64;
        if let Some(vault) = self.state.lock().await.as_mut()
            && vault.epoch == binding.epoch
            && let Ok(index) = vault.index(binding.key)
        {
            vault.diagnostic = Some(diagnostic);
            if let Err(error) = result {
                invalidate(vault, index, error)?;
            }
            vault.notice = result.err().map(|error| error.0);
        }
        result
    }
}

fn require_plan(account: &Account) -> Result<()> {
    match account.status() {
        AccountStatus::Authorized => Ok(()),
        AccountStatus::Disconnected => Err(Failure("chatgptDisconnected")),
        AccountStatus::IdentityOnly => Err(Failure("chatgptPermission")),
        AccountStatus::NotEligible => Err(Failure("chatgptNotEligible")),
        AccountStatus::Expired => Err(Failure("chatgptExpired")),
        AccountStatus::Revoked => Err(Failure("chatgptRevoked")),
    }
}

fn invalidate(vault: &mut Vault, index: usize, error: Failure) -> Result<()> {
    let account = &mut vault.store.accounts[index];
    match error.0 {
        "chatgptExpired" | "chatgptRevoked" => {
            account.tokens = None;
            account.inactive = if error.0 == "chatgptRevoked" {
                AccountStatus::Revoked
            } else {
                AccountStatus::Expired
            };
        }
        "chatgptNotEligible" => account.inactive = AccountStatus::NotEligible,
        "quota" => {
            account.quota_blocked = true;
            vault.dirty = true;
            return vault.flush();
        }
        "chatgptPermission" => {
            if let Some(tokens) = &mut account.tokens {
                tokens
                    .scopes
                    .retain(|scope| scope != "chatgpt.tokens.use.direct");
            }
        }
        _ => return Ok(()),
    }
    account.models.clear();
    vault.dirty = true;
    vault.flush()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn network_failure(error: reqwest::Error) -> Failure {
    Failure(if error.is_timeout() {
        "timeout"
    } else {
        "network"
    })
}

fn account_client() -> Result<Client> {
    local_provider::client_with_timeout(Duration::from_secs(15)).map_err(Failure)
}

fn oauth_failure(code: &str) -> Failure {
    Failure(match code {
        "access_denied" => "chatgptConsentDenied",
        "invalid_grant" | "invalid_refresh_token" | "refresh_token_expired" | "token_expired" => {
            "chatgptExpired"
        }
        "refresh_token_invalidated" | "refresh_token_reused" | "token_revoked" => "chatgptRevoked",
        "invalid_client" => "chatgptRegistration",
        "subscription_sharing_invalid_user" => "chatgptAdmission",
        "insufficient_scope"
        | "subscription_sharing_scope_required"
        | "chatpass_v2_scope_not_authorized"
        | "chatpass_v2_invalid_authorization_context" => "chatgptPermission",
        "subscription_sharing_user_not_eligible" => "chatgptNotEligible",
        "subscription_sharing_usage_limit_exceeded" | "rate_limit_exceeded" => "quota",
        "subscription_sharing_usage_unavailable"
        | "subscription_sharing_user_unavailable"
        | "temporarily_unavailable" => "chatgptUnavailable",
        "subscription_sharing_unsupported_capability" => "chatgptCapability",
        "subscription_sharing_route_not_supported" => "chatgptRoute",
        _ => "chatgptService",
    })
}

fn error_code(value: &Value) -> Option<&str> {
    value
        .pointer("/error/code")
        .or_else(|| value.get("code"))
        .or_else(|| value.get("error"))
        .and_then(Value::as_str)
}

async fn checked(response: Response) -> Result<Response> {
    checked_with(response, &mut Diagnostic::default()).await
}

async fn checked_with(mut response: Response, diagnostic: &mut Diagnostic) -> Result<Response> {
    let status = response.status();
    diagnostic.status = Some(status.as_u16());
    diagnostic.request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .filter(|id| {
            id.len() <= 128
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
        })
        .map(str::to_owned);
    if status.is_success() {
        return Ok(response);
    }
    let value = body(&mut response)
        .await
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    diagnostic.outcome = "http";
    diagnostic.shape = Some(shape(value.as_ref()));
    if let Some(value) = &value {
        diagnostic.describe(value);
    }
    if let Some(error) = value.as_ref().and_then(recognized) {
        return Err(error);
    }
    Err(Failure(match status {
        StatusCode::UNAUTHORIZED => "chatgptAdmission",
        StatusCode::FORBIDDEN => "chatgptRestricted",
        StatusCode::PAYMENT_REQUIRED | StatusCode::TOO_MANY_REQUESTS => "quota",
        status if status.is_server_error() => "chatgptUnavailable",
        _ => "chatgptService",
    }))
}

fn shape(value: Option<&Value>) -> &'static str {
    match value {
        Some(value) if value.get("error").is_some() => "error",
        Some(value) if value.get("detail").is_some() => "detail",
        Some(_) => "json",
        None => "other",
    }
}

fn recognized(value: &Value) -> Option<Failure> {
    error_code(value)
        .map(oauth_failure)
        .filter(|error| *error != Failure("chatgptService"))
}

async fn body(response: &mut Response) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_failure)? {
        if bytes.len() + chunk.len() > MAX_DOCUMENT {
            return Err(Failure("response"));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn json_response<T: DeserializeOwned>(request: RequestBuilder) -> Result<T> {
    json_response_with(request, &mut Diagnostic::default()).await
}

async fn json_response_with<T: DeserializeOwned>(
    request: RequestBuilder,
    diagnostic: &mut Diagnostic,
) -> Result<T> {
    let mut response =
        checked_with(request.send().await.map_err(network_failure)?, diagnostic).await?;
    serde_json::from_slice(&body(&mut response).await?).map_err(|_| Failure("response"))
}

#[cfg(test)]
mod tests;

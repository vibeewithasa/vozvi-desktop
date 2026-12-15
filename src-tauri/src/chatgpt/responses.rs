use super::{
    Diagnostic, Failure, Result, body, checked_with, error_code, oauth_failure, recognized, safe,
    shape,
};
use crate::local_provider::{MAX_ANSWER, sse};
use crate::prompt_builder::Message;
use reqwest::Client;
use serde_json::{Value, json};

fn request(model: &str, messages: &[Message]) -> Result<Value> {
    let (instructions, input) = match messages.split_first() {
        Some((first, rest)) if first.role == "system" => (Some(&first.content), rest),
        _ => (None, messages),
    };
    if input.is_empty()
        || input
            .iter()
            .any(|message| !matches!(message.role, "user" | "assistant"))
    {
        return Err(Failure("response"));
    }
    let mut request = json!({
        "model": model,
        "input": input,
        "stream": true,
        "store": false
    });
    if let Some(instructions) = instructions {
        request["instructions"] = json!(instructions);
    }
    Ok(request)
}

pub async fn complete(
    client: &Client,
    endpoint: &str,
    access: &str,
    model: &str,
    messages: &[Message],
    diagnostic: &mut Diagnostic,
    mut receive: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    let sent = client
        .post(endpoint)
        .bearer_auth(access)
        .header(reqwest::header::ACCEPT, "text/event-stream")
        .json(&request(model, messages)?)
        .send()
        .await
        .map_err(|error| {
            let failure = super::network_failure(error);
            diagnostic.outcome = failure.0;
            failure
        })?;
    let mut response = checked_with(sent, diagnostic).await?;
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_ascii_lowercase());
    diagnostic.content_type = content_type
        .as_deref()
        .map(|value| value.chars().take(100).collect());
    // The documentation names no content type, so only a JSON body is refused up front. A missing
    // or unusual type is still read as a stream, which succeeds only with `response.completed`.
    if content_type.is_some_and(|value| value.contains("json")) {
        let value = body(&mut response)
            .await
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        diagnostic.outcome = "jsonBody";
        diagnostic.shape = Some(shape(value.as_ref()));
        if let Some(value) = &value {
            diagnostic.describe(value);
        }
        return Err(value
            .as_ref()
            .and_then(recognized)
            .unwrap_or(Failure("response")));
    }
    let mut length = 0usize;
    let mut delta_error = None;
    let completion = sse(&mut response, |data| {
        if data == b"[DONE]" {
            diagnostic.outcome = "doneBeforeCompleted";
            return Err("chatgptInterrupted");
        }
        let event: Value = serde_json::from_slice(data).map_err(|_| {
            diagnostic.outcome = "invalidJson";
            "response"
        })?;
        let kind = event["type"].as_str().unwrap_or_default();
        diagnostic.saw(kind);
        match kind {
            "response.output_text.delta" => {
                let delta = event["delta"].as_str().ok_or_else(|| {
                    diagnostic.outcome = "invalidDelta";
                    "response"
                })?;
                length = length.saturating_add(delta.len());
                if length > MAX_ANSWER {
                    diagnostic.outcome = "answerTooLong";
                    return Err("response");
                }
                if !delta.is_empty() {
                    diagnostic.text_deltas += 1;
                    if let Err(error) = receive(delta) {
                        delta_error = Some(error);
                        return Err("cancelled");
                    }
                }
            }
            "response.completed" => {
                let status = event.pointer("/response/status").and_then(Value::as_str);
                if status.is_none_or(|status| status == "completed") {
                    return Ok(true);
                }
                diagnostic.code = status.and_then(safe);
            }
            "response.incomplete" => {
                diagnostic.outcome = "incomplete";
                diagnostic.code = event
                    .pointer("/response/incomplete_details/reason")
                    .and_then(Value::as_str)
                    .and_then(safe);
                return Err("incomplete");
            }
            _ if kind == "response.failed"
                || kind == "error"
                || (kind.is_empty() && event.get("error").is_some()) =>
            {
                let value = event.get("response").unwrap_or(&event);
                diagnostic.outcome = if kind == "response.failed" {
                    "failed"
                } else {
                    "errorEvent"
                };
                diagnostic.describe(value);
                let error = error_code(value)
                    .map(oauth_failure)
                    .unwrap_or(Failure("chatgptService"));
                return Err(error.0);
            }
            _ => {}
        }
        Ok(false)
    })
    .await;
    if let Some(error) = delta_error {
        diagnostic.outcome = "cancelled";
        return Err(error);
    }
    let (outcome, result) = match completion {
        Ok(true) if length > 0 => ("completed", Ok(())),
        Ok(true) => ("noText", Err(Failure("chatgptEmpty"))),
        Ok(false) | Err("streamInterrupted") => ("streamEnded", Err(Failure("chatgptInterrupted"))),
        Err("network") => ("network", Err(Failure("chatgptInterrupted"))),
        Err("timeout") => ("timeout", Err(Failure("timeout"))),
        // Every other error from the event handler already named its outcome.
        Err(error) => ("frameTooLarge", Err(Failure(error))),
    };
    if diagnostic.outcome.is_empty() {
        diagnostic.outcome = outcome;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::documents::{Category, Document, Extraction, Format};
    use crate::local_settings::Settings;
    use crate::prompt_builder::{History, Prompt, Variation};

    #[test]
    fn serializes_existing_prompt_without_chat_completions_fields() {
        let mut settings = Settings::default();
        settings.share_profile = true;
        settings.profile.about = "PROFILE_MARKER".into();
        settings.job.description = "HIDDEN_VACANCY".into();
        settings.custom.enabled = true;
        settings.custom.text = "CUSTOM_MARKER".into();
        let mut history = History::default();
        history.reset(Some(1));
        history.remember(1, "first", "OLD_QUESTION", "OLD_ANSWER");
        let messages = Prompt::new(&settings, &[], &history, Some(1), "2", "CURRENT_QUESTION")
            .messages(Variation::Shorter);
        let json = request("chosen-slug", &messages).unwrap();
        assert_eq!(json["model"], "chosen-slug");
        assert_eq!(json["store"], false);
        assert_eq!(json["stream"], true);
        assert_eq!(json.as_object().unwrap().len(), 5);
        assert_eq!(json["input"][0]["role"], "user");
        assert_eq!(json["instructions"], messages[0].content);
        let input = json["input"].to_string();
        for marker in [
            "PROFILE_MARKER",
            "CUSTOM_MARKER",
            "OLD_ANSWER",
            "CURRENT_QUESTION",
        ] {
            assert!(input.contains(marker));
        }
        assert!(!input.contains("HIDDEN_VACANCY"));
    }

    #[test]
    fn sends_only_excerpts_of_enabled_documents_in_shared_categories() {
        let document = |category, enabled, text: &str| Document {
            id: uuid::Uuid::new_v4(),
            name: "PRIVATE_FILE_NAME.txt".into(),
            format: Format::Txt,
            size: 1,
            category,
            status: Extraction::Complete,
            enabled,
            text: text.into(),
        };
        let library = [
            document(Category::Profile, true, "SHARED_EXCERPT"),
            document(Category::Profile, false, "DISABLED_DOCUMENT"),
            document(Category::Job, true, "UNSHARED_CATEGORY"),
        ];
        let mut settings = Settings::default();
        settings.share_profile = true;
        let messages = Prompt::new(
            &settings,
            &library,
            &History::default(),
            Some(1),
            "1",
            "CURRENT_QUESTION",
        )
        .messages(Variation::Original);
        let json = request("chosen-slug", &messages).unwrap().to_string();
        assert!(json.contains("SHARED_EXCERPT"));
        for hidden in [
            "DISABLED_DOCUMENT",
            "UNSHARED_CATEGORY",
            "PRIVATE_FILE_NAME",
        ] {
            assert!(!json.contains(hidden), "{hidden}");
        }
    }
}

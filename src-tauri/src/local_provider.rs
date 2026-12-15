use crate::local_settings::{Stored, endpoint};
use crate::prompt_builder::Message;
use reqwest::{Client, Response, StatusCode};
use serde_json::{Value, json};
use std::time::Duration;

const MAX_FRAME: usize = 256 * 1024;
pub const MAX_ANSWER: usize = 32 * 1024;

pub fn client() -> Result<Client, &'static str> {
    client_with_timeout(Duration::from_secs(75))
}

pub fn client_with_timeout(timeout: Duration) -> Result<Client, &'static str> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .build()
        .map_err(|_| "network")
}

pub async fn complete(
    client: &Client,
    stored: &Stored,
    messages: &[Message],
    mut receive: impl FnMut(&str) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let settings = &stored.settings;
    if settings.endpoint.is_empty() || settings.model.is_empty() {
        return Err("provider");
    }
    let url = endpoint(&settings.endpoint)?;
    let request = client.post(url).json(&json!({
        "model": settings.model,
        "stream": true,
        "messages": messages
    }));
    let request = if stored.credential.is_empty() {
        request
    } else {
        request.bearer_auth(&stored.credential)
    };
    let mut response = request.send().await.map_err(network_error)?;
    match response.status() {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err("credential"),
        StatusCode::PAYMENT_REQUIRED | StatusCode::TOO_MANY_REQUESTS => return Err("quota"),
        status if !status.is_success() => return Err("provider"),
        _ => {}
    }
    let is_sse = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"));
    let mut written = 0;
    let mut append = |text: &str| {
        written += text.len();
        if written > MAX_ANSWER {
            return Err("response");
        }
        if !text.is_empty() {
            receive(text)?;
        }
        Ok(())
    };
    if is_sse {
        stream(&mut response, &mut append).await?;
    } else {
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(network_error)? {
            append_bounded(&mut body, &chunk)?;
        }
        let value = parse(&body)?;
        finish_reason(&value)?;
        if let Some(text) = value
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
        {
            append(text)?;
        }
    }
    if written == 0 {
        return Err("response");
    }
    Ok(())
}

fn network_error(error: reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "timeout"
    } else {
        "network"
    }
}

fn append_bounded(buffer: &mut Vec<u8>, bytes: &[u8]) -> Result<(), &'static str> {
    if buffer.len().saturating_add(bytes.len()) > MAX_FRAME {
        return Err("response");
    }
    buffer.extend_from_slice(bytes);
    Ok(())
}

fn parse(bytes: &[u8]) -> Result<Value, &'static str> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| "response")?;
    if let Some(error) = value.get("error") {
        return Err(match error.get("code").and_then(Value::as_str) {
            Some("insufficient_quota" | "rate_limit_exceeded") => "quota",
            Some("invalid_api_key") => "credential",
            _ => "provider",
        });
    }
    Ok(value)
}

fn finish_reason(value: &Value) -> Result<bool, &'static str> {
    match value
        .pointer("/choices/0/finish_reason")
        .and_then(Value::as_str)
    {
        None => Ok(false),
        Some("stop") => Ok(true),
        Some(_) => Err("incomplete"),
    }
}

async fn stream(
    response: &mut Response,
    append: &mut impl FnMut(&str) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let mut finished = false;
    let done = sse(response, |data| {
        if data == b"[DONE]" {
            return Ok(true);
        }
        let value = parse(data)?;
        if let Some(text) = value
            .pointer("/choices/0/delta/content")
            .and_then(Value::as_str)
        {
            append(text)?;
        }
        finished |= finish_reason(&value)?;
        Ok(false)
    })
    .await
    .map_err(|error| {
        if error == "streamInterrupted" {
            "response"
        } else {
            error
        }
    })?;
    if done || finished {
        Ok(())
    } else {
        Err("response")
    }
}

pub async fn sse(
    response: &mut Response,
    mut event_received: impl FnMut(&[u8]) -> Result<bool, &'static str>,
) -> Result<bool, &'static str> {
    let mut line = Vec::new();
    let mut event = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        for part in chunk.split_inclusive(|byte| *byte == b'\n') {
            append_bounded(&mut line, part)?;
            if !line.ends_with(b"\n") {
                continue;
            }
            let data_line = line.strip_suffix(b"\n").unwrap_or_default();
            let data_line = data_line.strip_suffix(b"\r").unwrap_or(data_line);
            if let Some(data) = data_line.strip_prefix(b"data:") {
                append_bounded(&mut event, data.strip_prefix(b" ").unwrap_or(data))?;
                append_bounded(&mut event, b"\n")?;
            } else if data_line.is_empty() && !event.is_empty() {
                if event_received(event.trim_ascii())? {
                    return Ok(true);
                }
                event.clear();
            }
            line.clear();
        }
    }
    if event.is_empty() && line.is_empty() {
        Ok(false)
    } else {
        Err("streamInterrupted")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local_settings::Settings;
    use crate::prompt_builder::{History, Prompt, Variation};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    #[test]
    fn streams_against_loopback_without_sharing_private_profile() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap();
        let peer = std::thread::spawn(move || {
            let (mut socket, _) = server.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&socket);
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let request: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(request["stream"], true);
            let content = request["messages"][1]["content"].as_str().unwrap();
            assert!(content.contains("Explain ownership"));
            assert!(!content.contains("professionalProfile"));
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").unwrap();
            socket
                .write_all("data: {\"choices\":[{\"delta\":{\"content\":\"s".as_bytes())
                .unwrap();
            let utf8 = "í".as_bytes();
            socket.write_all(&utf8[..1]).unwrap();
            std::thread::sleep(Duration::from_millis(30));
            socket.write_all(&utf8[1..]).unwrap();
            socket.write_all(b"\"}}]}\r\n\r\n").unwrap();
            std::thread::sleep(Duration::from_millis(140));
            socket.write_all(b"data: {\"choices\":[{\"delta\":{\"content\":\", claro\"}}]}\r\n\r\ndata: [DONE]\r\n\r\n").unwrap();
        });
        let mut settings = Settings::default();
        settings.endpoint = format!("http://{address}/v1/chat/completions");
        settings.model = "test".into();
        let stored = Stored {
            settings,
            credential: String::new(),
        };
        let mut chunks = Vec::new();
        let start = Instant::now();
        tauri::async_runtime::block_on(complete(
            &client().unwrap(),
            &stored,
            &Prompt::new(
                &stored.settings,
                &[],
                &History::default(),
                None,
                "1",
                "Explain ownership.",
            )
            .messages(Variation::Original),
            |text| {
                chunks.push((start.elapsed(), text.to_owned()));
                Ok(())
            },
        ))
        .unwrap();
        peer.join().unwrap();
        assert_eq!(
            chunks
                .iter()
                .map(|(_, text)| text.as_str())
                .collect::<String>(),
            "sí, claro"
        );
        assert!(chunks[1].0.saturating_sub(chunks[0].0) > Duration::from_millis(50));
    }
}
